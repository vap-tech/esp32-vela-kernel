use vela_kernel::{
    capability::{self as cap, Authority},
    dma::DmaDirection,
    errno::Errno,
    event::WaitOutcome,
    id::{Handle, Pid, ProcSlot},
    lifecycle,
    memory::MemoryClass,
    task::{Context, Wait},
};

use super::Args;
use crate::{
    arch, board,
    dma::{DMA_CH_GDMA_AHB_CH1, prepare_dma_buffer},
    pmp,
    runtime::{IRQ_SLOT_CONSOLE_RX, IRQ_SLOT_KBD, Runtime, device_wait},
    soc, syscall,
    usermem::{copy_from_user, copy_to_user_within},
};

impl Runtime {
    pub(super) fn sys_audio_stream(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        let owner = self.processes.slot(current).id;
        let now = self.scheduler.uptime().raw();
        match args.a0 {
            // SAFETY: dispatch owns the runtime lock and masks local IRQs.
            syscall::AUDIO_OPEN => unsafe { self.audio.open(owner, now) },
            syscall::AUDIO_CLOSE => unsafe { self.audio.close(owner) },
            syscall::AUDIO_POLL => self.audio.poll(owner),
            syscall::AUDIO_PUSH => {
                let mut pcm = [0; syscall::AUDIO_PCM_BYTES];
                let pcm = pcm.get_mut(..args.a2 as usize).ok_or(Errno::Einval)?;
                if args.a3 > 1 {
                    return Err(Errno::Einval);
                }
                copy_from_user(self.memory(), args.a1 as usize, pcm)?;
                unsafe { self.audio.push(owner, pcm, args.a3 == 1, now) }
            }
            _ => Err(Errno::Einval),
        }
    }

    fn release_sd_export_buffer(&mut self) {
        if let Some(region) = self.sd_export_buffer.take() {
            let _ = self.display.set_psram_region_mapped(region, false);
            let _ = self.allocator.free(Pid::KERNEL, region);
        }
    }

    pub(crate) fn stop_sd_export(&mut self, host_ejected: bool) {
        self.sd_export_interrupted = !host_ejected && self.usb_storage.writable();
        // SAFETY: device ownership changes are serialized by KERNEL_LOCK.
        unsafe {
            self.usb_storage.stop();
            // An interrupted writer may still have dirty state on the host.
            soc::sdcard::set_exported(self.sd_export_interrupted);
        };
        self.release_sd_export_buffer();
        self.sd_export_owner = None;
        self.sd_partition = None;
        self.sd_epoch = (self.sd_epoch % i32::MAX as u32) + 1;
    }

    pub(super) fn sys_sd_export(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        lifecycle::require_authority(
            &self.processes,
            current,
            Handle(args.a0),
            Authority::Display,
            cap::CONTROL,
        )?;
        let owner = self.processes.slot(current).id;
        match args.a1 {
            syscall::SD_EXPORT_START | syscall::SD_EXPORT_START_RW => {
                if self.sd_export_interrupted && args.a1 == syscall::SD_EXPORT_START {
                    return Err(Errno::Ebusy);
                }
                if self.sd_export_owner.is_some() {
                    return Err(Errno::Ebusy);
                }
                let writable = args.a1 == syscall::SD_EXPORT_START_RW;
                if writable {
                    self.ensure_psram_pool()?;
                    let region = self.allocator.allocate_in(
                        MemoryClass::Psram,
                        Pid::KERNEL,
                        soc::usb_storage::WRITE_BATCH_BYTES,
                    )?;
                    self.sd_export_buffer = Some(region);
                    if !self.display.set_psram_region_mapped(region, true) {
                        self.release_sd_export_buffer();
                        return Err(Errno::Eio);
                    }
                    // SAFETY: the mapped PSRAM region is exclusively kernel-owned.
                    unsafe { core::ptr::write_bytes(region.base as *mut u8, 0, region.size) };
                }
                // SAFETY: all USB device transfers use bounded, serialized polling.
                let display = &mut self.display;
                if let Err(error) =
                    unsafe { self.usb_storage.start(writable, &mut || display.tick()) }
                {
                    self.release_sd_export_buffer();
                    return Err(error);
                }
                self.sd_export_owner = Some(owner);
            }
            syscall::SD_EXPORT_POLL if self.sd_export_owner == Some(owner) => {
                // SAFETY: this PSRAM allocation belongs to the kernel, has
                // no user mappings, and is initialized before forming a slice.
                let staging = if let Some(region) = self.sd_export_buffer {
                    unsafe { core::slice::from_raw_parts_mut(region.base as *mut u8, region.size) }
                } else {
                    &mut []
                };
                let display = &mut self.display;
                return match unsafe { self.usb_storage.poll(staging, &mut || display.tick()) } {
                    Ok(syscall::SD_EXPORT_EJECTED) => {
                        self.stop_sd_export(true);
                        Ok(syscall::SD_EXPORT_EJECTED)
                    }
                    Ok(active) => Ok(active),
                    Err(error) => {
                        self.stop_sd_export(false);
                        Err(error)
                    }
                };
            }
            syscall::SD_EXPORT_STOP if self.sd_export_owner == Some(owner) => {
                if self.usb_storage.writable() {
                    return Err(Errno::Ebusy);
                }
                self.stop_sd_export(false);
            }
            _ => return Err(Errno::Einval),
        }
        Ok(0)
    }

    pub(super) fn sys_sd_partition(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        let profiled = args.a3 & syscall::IO_PROFILE != 0;
        let mode = args.a3 & !syscall::IO_PROFILE;
        if profiled
            && (args.a2 == 0
                || !matches!(
                    mode,
                    0 | syscall::SD_PARTITION_READ_BATCH | syscall::SD_PARTITION_READ_BULK
                ))
        {
            return Err(Errno::Einval);
        }
        let is_write = matches!(
            mode,
            syscall::SD_PARTITION_WRITE | syscall::SD_PARTITION_WRITE_BATCH
        );
        lifecycle::require_authority(
            &self.processes,
            current,
            Handle(args.a0),
            Authority::SdSystemPartition,
            if is_write { cap::WRITE } else { cap::READ },
        )?;
        if unsafe { soc::sdcard::exported() } {
            return Err(Errno::Ebusy);
        }
        if args.a2 == 0 && mode == syscall::SD_PARTITION_EPOCH {
            return Ok(self.sd_epoch);
        }
        if args.a2 == 0 {
            if mode != 0 {
                return Err(Errno::Einval);
            }
            self.sd_partition = None;
            // Cold SD initialization can outlast the scanout descriptor ring
            // while KERNEL_LOCK masks timer interrupts.
            let partition = unsafe { soc::sdcard::system_partition(&mut || self.display.tick()) }
                .map_err(|_| Errno::Eio)?;
            self.sd_partition = Some(partition);
            return Ok(partition.1);
        }
        let (start, count) = self.sd_partition.ok_or(Errno::Einval)?;
        if mode == syscall::SD_PARTITION_READ_BULK {
            let bytes = args.a4 as usize;
            if !(1..=4096).contains(&bytes) {
                return Err(Errno::Einval);
            }
            let sectors = bytes.div_ceil(512) as u32;
            if args.a1.checked_add(sectors).is_none_or(|end| end > count) {
                return Err(Errno::Einval);
            }
            // The token is bound to this server and to an active root RPC.
            // Its writable grant, offset and exact byte length authorize the
            // destination. No PID or foreign pointer is supplied by the driver.
            let (owner, destination) = self.calls.prepare_bulk_io(
                args.a2,
                self.scheduler.current,
                args.a5 as usize,
                bytes,
                true,
            )?;
            if !self.processes.slot(owner).memory.permits(
                destination,
                bytes,
                vela_kernel::process::WRITE,
            ) {
                return Err(Errno::Efault);
            }
            let started = if profiled {
                unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)?
            } else {
                0
            };
            let data = unsafe {
                soc::sdcard::read_sectors_dma_with(start + args.a1, sectors as usize, &mut || {
                    self.display.tick()
                })
            }
            .map_err(|_| {
                self.sd_partition = None;
                Errno::Eio
            })?;
            let completed = if profiled {
                unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)?
            } else {
                0
            };
            if profiled {
                self.read_profile.sd_ticks += completed - started;
            }
            self.read_profile.sd_calls += 1;
            // SAFETY: DMA initialized ceil(bytes/512) sectors. KERNEL_LOCK
            // prevents buffer reuse, call cancellation, teardown and unmapping
            // until this exact-length copy has completed. DMA never targets U-mode.
            let data = unsafe { core::slice::from_raw_parts(data, bytes) };
            copy_to_user_within(&self.processes.slot(owner).memory, destination, bytes, data)?;
            if profiled {
                self.read_profile.sd_copy_ticks +=
                    unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)? - completed;
            }
            return Ok(0);
        }
        if mode == syscall::SD_PARTITION_WRITE_BATCH {
            let bytes =
                syscall::sd_partition_batch_bytes(args.a1, args.a4, count).ok_or(Errno::Einval)?;
            if !self.readable(args.a2 as usize, bytes) {
                return Err(Errno::Efault);
            }
            let memory = &self.processes.slot(current).memory;
            let display = &mut self.display;
            let mut copied = Ok(());
            // KERNEL_LOCK keeps the complete validated mapping stable. Copy
            // straight into private DMA SRAM, with no 4-KiB kernel stack array.
            let result = unsafe {
                soc::sdcard::write_sectors_dma_with(
                    start + args.a1,
                    args.a4 as usize,
                    |buffer| {
                        copied = copy_from_user(memory, args.a2 as usize, buffer);
                        copied.is_ok()
                    },
                    &mut || display.tick(),
                )
            };
            copied?; // A rejected copy never starts IO or invalidates the mount.
            result.map_err(|_| {
                self.sd_partition = None;
                Errno::Eio
            })?;
            return Ok(0);
        }
        if mode == syscall::SD_PARTITION_READ_BATCH {
            let sectors = args.a4;
            if !(1..=8).contains(&sectors)
                || args.a1.checked_add(sectors).is_none_or(|end| end > count)
                || !self.writable(args.a2 as usize, sectors as usize * 512)
            {
                return Err(Errno::Einval);
            }
            // KERNEL_LOCK serializes DMA and excludes changes to the validated
            // address space until the private driver buffer has been copied.
            let started = if profiled {
                unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)?
            } else {
                0
            };
            let data = unsafe {
                soc::sdcard::read_sectors_dma_with(start + args.a1, sectors as usize, &mut || {
                    self.display.tick()
                })
            }
            .map_err(|_| {
                self.sd_partition = None;
                Errno::Eio
            })?;
            let completed = if profiled {
                unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)?
            } else {
                0
            };
            if profiled {
                self.read_profile.sd_ticks += completed - started;
            }
            self.read_profile.sd_calls += 1;
            // SAFETY: completed DMA initialized this many bytes; no other SD
            // operation can reuse its buffer while KERNEL_LOCK is held.
            let data = unsafe { core::slice::from_raw_parts(data, sectors as usize * 512) };
            copy_to_user_within(self.memory(), args.a2 as usize, data.len(), data)?;
            if profiled {
                self.read_profile.sd_copy_ticks +=
                    unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)? - completed;
            }
            return Ok(0);
        }
        let mut sector = [0; 512];
        if args.a1 >= count {
            return Err(Errno::Einval);
        }
        if is_write {
            copy_from_user(self.memory(), args.a2 as usize, &mut sector)?;
            unsafe {
                soc::sdcard::write_sector_with(start + args.a1, &sector, &mut || {
                    self.display.tick()
                })
            }
            .map_err(|_| {
                self.sd_partition = None;
                Errno::Eio
            })?;
            return Ok(0);
        }
        if mode != 0 || !self.writable(args.a2 as usize, sector.len()) {
            return Err(Errno::Einval);
        }
        // Serialized with legacy SD accesses by KERNEL_LOCK. DMA writes only
        // to the driver's buffer. Copy to U-mode after completion.
        let started = if profiled {
            unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)?
        } else {
            0
        };
        unsafe {
            soc::sdcard::read_sector_with(start + args.a1, &mut sector, &mut || self.display.tick())
        }
        .map_err(|_| {
            self.sd_partition = None;
            Errno::Eio
        })?;
        let completed = if profiled {
            unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)?
        } else {
            0
        };
        if profiled {
            self.read_profile.sd_ticks += completed - started;
        }
        self.read_profile.sd_calls += 1;
        copy_to_user_within(self.memory(), args.a2 as usize, sector.len(), &sector)?;
        if profiled {
            self.read_profile.sd_copy_ticks +=
                unsafe { soc::timer::counter_16mhz() }.ok_or(Errno::Eio)? - completed;
        }
        Ok(0)
    }

    pub(super) fn sys_write(&mut self, args: Args) -> Result<u32, Errno> {
        let length = args.a1 as usize;
        if length > 128 {
            return Err(Errno::Einval);
        }
        let mut buffer = [0u8; 128];
        copy_from_user(self.memory(), args.a0 as usize, &mut buffer[..length])?;
        Ok(self.console.write_bytes(&buffer[..length]) as u32)
    }

    pub(super) fn sys_display_test(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        lifecycle::require_authority(
            &self.processes,
            current,
            Handle(args.a0),
            Authority::Display,
            cap::CONTROL,
        )?;
        let before_rates = unsafe { soc::clock::rates_mhz() };
        if let Some(now_16m) = unsafe { soc::timer::counter_16mhz() } {
            for hart in &mut self.harts {
                hart.cycles.sync_clock(now_16m, before_rates.cpu);
            }
        }
        let caller = self.processes.slot(current).id;
        let (diag, result) = self.display.step(
            args.a1,
            args.a2 as usize,
            caller,
            &mut self.allocator,
            &mut self.dma,
        );
        let after_rates = unsafe { soc::clock::rates_mhz() };
        if after_rates.cpu != before_rates.cpu {
            if let Some(now_16m) = unsafe { soc::timer::counter_16mhz() } {
                for hart in &mut self.harts {
                    hart.cycles.sync_clock(now_16m, after_rates.cpu);
                }
            }
        }
        if after_rates.cpu >= 180 {
            self.active_high_180mhz = true;
        }
        if let Some(diag) = diag {
            use core::fmt::Write;
            let _ = write!(self.console, "{diag}");
        }
        result
    }

    pub(super) fn sys_dma_copy(
        &mut self,
        current: ProcSlot,
        args: Args,
        switch: &mut bool,
    ) -> Result<u32, Errno> {
        let pid = self.processes.slot(current).id;
        let (channel, len) = if args.a1 != 0 {
            let (idx, _) = lifecycle::resolve_dma_channel(
                &self.processes,
                &self.dma,
                current,
                Handle(args.a0),
                cap::READ | cap::WRITE | cap::WAIT,
            )?;
            (idx, args.a1 as usize)
        } else {
            (DMA_CH_GDMA_AHB_CH1, args.a0 as usize)
        };
        if channel != DMA_CH_GDMA_AHB_CH1 || !self.dma.is_cpu_owner(channel, pid) {
            return Err(Errno::Eperm);
        }
        if len == 0 || len > soc::dma::HALF || len % 4 != 0 {
            return Err(Errno::Einval);
        }
        let page = soc::dma::page();
        let space = &mut self.processes.slot_mut(current).memory;
        space.dma_access(page, false)?;
        let prepared = pmp::Prepared::new(space).unwrap();
        assert!(unsafe { prepared.activate(true) });
        let hart = self.scheduler.active_hart;
        self.pmp_images[current.index()] = Some((space.revision, prepared, 1u8 << hart));
        self.harts[hart].active_space = Some((current, space.revision));
        self.shootdown_stale_remote_pmp();
        let deadline = self.scheduler.uptime().saturating_add(100);
        prepare_dma_buffer(page, DmaDirection::MemToMem, false);
        self.dma
            .submit(
                channel,
                pid,
                MemoryClass::Sram,
                page,
                DmaDirection::MemToMem,
                len,
                Some(deadline),
                false,
            )
            .unwrap();
        self.scheduler.block(Wait::Device {
            domain: device_wait::DMA,
            token: channel as u32,
            pointer: page.base,
        });
        unsafe {
            soc::dma::start(len);
        }
        *switch = true;
        Ok(0)
    }

    pub(super) fn sys_event_wait(
        &mut self,
        current: ProcSlot,
        args: Args,
        switch: &mut bool,
    ) -> Result<u32, Errno> {
        let timeout = args.a1;
        if timeout > 6000 {
            return Err(Errno::Einval);
        }
        let (_, object) = lifecycle::resolve_event(
            &self.processes,
            &self.events,
            current,
            Handle(args.a0),
            cap::WAIT | cap::ACK,
        )?;
        let deadline = if timeout == 0 {
            None
        } else {
            Some(self.scheduler.uptime().saturating_add(u64::from(timeout)))
        };
        let console = &mut self.console;
        let outcome = self
            .events
            .wait(object, &mut self.scheduler, deadline, |index| {
                if index == IRQ_SLOT_CONSOLE_RX {
                    console.arm_rx_irq()
                } else if index == IRQ_SLOT_KBD {
                    // SAFETY: serialized by KERNEL_LOCK with IRQs masked.
                    unsafe { soc::gpio_irq::arm() }
                } else {
                    true
                }
            })?;
        if outcome == WaitOutcome::Blocked {
            *switch = true;
        }
        Ok(0)
    }

    pub(super) fn sys_irq_ack(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        let (_, object) = lifecycle::resolve_event(
            &self.processes,
            &self.events,
            current,
            Handle(args.a0),
            cap::ACK,
        )?;
        let console = &mut self.console;
        self.events.ack(object, |index| {
            if index == IRQ_SLOT_CONSOLE_RX {
                let _ = console.arm_rx_irq();
            } else if index == IRQ_SLOT_KBD {
                // SAFETY: serialized by KERNEL_LOCK with IRQs masked.
                let _ = unsafe { soc::gpio_irq::arm() };
            }
        })?;
        Ok(0)
    }

    pub(super) fn sys_irq_bind(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        lifecycle::require_authority(
            &self.processes,
            current,
            Handle(args.a0),
            Authority::IrqControl,
            cap::CONTROL,
        )?;
        let index = usize::try_from(args.a1).map_err(|_| Errno::Einval)?;
        let handle = lifecycle::bind_event(
            &mut self.events,
            &mut self.processes,
            &mut self.scheduler,
            current,
            index,
            cap::READ | cap::WAIT | cap::ACK | cap::GRANT | cap::CONTROL,
        )?;
        self.mask_irq_slot(index);
        Ok(handle.raw())
    }

    pub(super) fn sys_irq_unbind(
        &mut self,
        current: ProcSlot,
        args: Args,
        switch: &mut bool,
    ) -> Result<u32, Errno> {
        if let Some(index) = lifecycle::unbind_event(
            &mut self.processes,
            &mut self.events,
            &mut self.scheduler,
            current,
            Handle(args.a0),
        )? {
            self.mask_irq_slot(index);
        }
        *switch = self.scheduler.should_preempt();
        Ok(0)
    }

    pub(super) fn sys_i2c_transfer(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        let addr = u8::try_from(args.a1).map_err(|_| Errno::Einval)?;
        let tx_ptr = args.a2 as usize;
        let tx_len = args.a3 as usize;
        let rx_ptr = args.a4 as usize;
        let rx_len = args.a5 as usize;
        if tx_len > syscall::I2C_MAX_BYTES || rx_len > syscall::I2C_MAX_BYTES {
            return Err(Errno::Einval);
        }
        // `tx_len == rx_len == 0` is an address-only probe, which needs READ only.
        let mut required_rights = 0u16;
        if tx_len > 0 {
            required_rights |= cap::WRITE;
        }
        if rx_len > 0 || tx_len == 0 {
            required_rights |= cap::READ;
        }
        let bus =
            lifecycle::require_i2c_bus(&self.processes, current, Handle(args.a0), required_rights)?;
        let mut tx = [0u8; syscall::I2C_MAX_BYTES];
        if tx_len > 0 {
            copy_from_user(self.memory(), tx_ptr, &mut tx[..tx_len])?;
        }
        if rx_len > 0 && !self.writable(rx_ptr, rx_len) {
            return Err(Errno::Efault);
        }
        let mut rx = [0u8; syscall::I2C_MAX_BYTES];
        // SAFETY: sole kernel owner of the Tab5 system I2C pins with IRQs masked.
        unsafe {
            board::i2c_transfer(bus, addr, &tx[..tx_len], &mut rx[..rx_len])?;
        }
        if rx_len > 0 {
            copy_to_user_within(self.memory(), rx_ptr, rx_len, &rx[..rx_len])?;
        }
        Ok(0)
    }

    /// Read console output from byte `a3` onward; returns the count and the next cursor.
    pub(super) fn sys_console_log(
        &mut self,
        current: ProcSlot,
        args: Args,
        frame: &mut arch::TrapFrame,
    ) -> Result<u32, Errno> {
        lifecycle::require_authority(
            &self.processes,
            current,
            Handle(args.a0),
            Authority::ConsoleLog,
            cap::READ,
        )?;
        let pointer = args.a1 as usize;
        let capacity = args.a2 as usize;
        if capacity == 0 || capacity > 128 {
            return Err(Errno::Einval);
        }
        if !self.writable(pointer, capacity) {
            return Err(Errno::Efault);
        }
        let mut buffer = [0u8; 128];
        let (count, next) = soc::console::log_read(args.a3, &mut buffer[..capacity]);
        copy_to_user_within(self.memory(), pointer, capacity, &buffer[..count])?;
        frame.set_return2(next);
        Ok(count as u32)
    }

    pub(super) fn sys_console_read(&mut self, current: ProcSlot, args: Args) -> Result<u32, Errno> {
        let (index, _) = lifecycle::resolve_event(
            &self.processes,
            &self.events,
            current,
            Handle(args.a0),
            cap::READ,
        )?;
        if index != IRQ_SLOT_CONSOLE_RX {
            return Err(Errno::Ebadf);
        }
        let pointer = args.a1 as usize;
        let capacity = args.a2 as usize;
        if capacity == 0 || capacity > 32 {
            return Err(Errno::Einval);
        }
        if !self.writable(pointer, capacity) {
            return Err(Errno::Efault);
        }
        let mut buffer = [0u8; 32];
        let mut count = 0;
        while count < capacity {
            let Some(byte) = self.console.read_byte() else {
                break;
            };
            buffer[count] = byte;
            count += 1;
        }
        copy_to_user_within(self.memory(), pointer, capacity, &buffer[..count])?;
        Ok(count as u32)
    }
}
