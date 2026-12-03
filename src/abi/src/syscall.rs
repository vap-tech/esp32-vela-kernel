//! Vela RV32 syscall ABI: `a7` = number, `a0..a5` = arguments, `a0` = result
//! (negative errno on failure), `a1` = optional secondary result.
//! No kernel pointers cross the ABI. Numbers are append-only.
pub const WRITE: u32 = 1; // a0=readable user buffer, a1=len (<=128 bytes)
pub const YIELD: u32 = 2;
pub const EXIT: u32 = 3;
pub const TICKS: u32 = 4; // low 32 bits of 100Hz uptime; wraps after ~497 days
pub const STATS: u32 = 5; // a0=writable user buffer, a1=byte len, a2=STATS_* selector
pub const STATS_SUMMARY: u32 = 0; // legacy summary (+ optional USB RX count)
pub const STATS_BYTES: usize = 44; // 4*u32, 2*u64, 3*u32, little-endian
pub const STATS_IRQ_BYTES: usize = STATS_BYTES + 8; // optional USB RX IRQ count at byte 44
pub const STATS_CPU: u32 = 1; // hart, clocks, mcycle breakdown, capacity, IRQ latency, DVFS/tickless, HP1 SMP
pub const STATS_CPU_BYTES: usize = 72; // legacy single-hart cpuinfo snapshot
pub const STATS_CPU_SMP_BYTES: usize = 128; // full 2-hart HP0+HP1 SMP cpuinfo snapshot
pub const STATS_IRQ: u32 = 2; // u64 counts: systimer0, usb_rx, gdma_ahb_ch1, lp_sentinel (+ ipi_hp0, ipi_hp1, pmp_shootdowns)
pub const STATS_IRQ_ALL_BYTES: usize = 32; // legacy 4-source IRQ table
pub const STATS_IRQ_SMP_BYTES: usize = 56; // 7-source SMP IRQ table (+ ipi_hp0, ipi_hp1, pmp_shootdowns)
pub const STATS_IRQ_FULL_BYTES: usize = 80; // 10-source table (+ kbd_gpio50, kbd_arm_low, kbd_arm_wait)
pub const STATS_STREAMS: u32 = 3; // DW-GDMA DSI scanout + GDMA-AHB CH1 counters
pub const STATS_STREAMS_BYTES: usize = 36;
pub const STATS_TASKS: u32 = 4; // 16 slots * 9 u32 words (tid, pid, meta, stack, preempt, ticks, cycles)
pub const STATS_TASKS_SLOTS: usize = 16;
pub const STATS_TASK_WORDS: usize = 9;
pub const STATS_TASKS_BYTES: usize = STATS_TASKS_SLOTS * STATS_TASK_WORDS * 4;
pub const STATS_SDCARD: u32 = 5; // state/flags, ocr, sectors, asset_lba, asset_bytes, read_sectors, written_sectors, errors (+ clk_khz, bench_write_kib_s, bench_read_kib_s)
pub const STATS_SDCARD_BYTES: usize = 32;
pub const STATS_SDCARD_EXT_BYTES: usize = 44;
/// Extended SD telemetry, appending attempted filesystem read commands at offset 44.
pub const STATS_SDCARD_IO_BYTES: usize = 48;
pub const STATS_RANDOM: u32 = 6; // hardware TRNG (0x5011_01a4 / 0x5011_01c0): cfg, last_raw, samples_lo, samples_hi, 8 random words
pub const STATS_RANDOM_BYTES: usize = 48;
pub const STATS_DISPLAY: u32 = 7; // u32 display and storage export flags
pub const DISPLAY_FLAG_WALLPAPER: u32 = 8;
pub const DISPLAY_MODE_WALLPAPER: u32 = 11;
pub const DISPLAY_FLAG_BLANKED: u32 = 1;
pub const DISPLAY_FLAG_SD_EXPORT: u32 = 2;
pub const DISPLAY_FLAG_SD_EXPORT_RW: u32 = 4;
pub const STATS_DISPLAY_BYTES: usize = 4;
/// Most recent U-mode fault since boot, zero-padded ASCII. All zero before the first fault.
pub const STATS_LAST_FAULT: u32 = 8;
pub const STATS_LAST_FAULT_BYTES: usize = 256;
// Userspace-facing ABI values; the kernel itself encodes via `Errno::to_abi`.
pub const EBADF: u32 = (-9i32) as u32;
pub const EFAULT: u32 = (-14i32) as u32;
pub const EBUSY: u32 = (-16i32) as u32;
pub const EINVAL: u32 = (-22i32) as u32;
pub const EPIPE: u32 = (-32i32) as u32;
pub const ENOSYS: u32 = (-38i32) as u32;
pub const ETIMEDOUT: u32 = (-110i32) as u32;

pub const ENDPOINT_CREATE: u32 = 6; // a0=flags (0=standard, ENDPOINT_STREAM=1 for pipe/stream EOF)
pub const ENDPOINT_STREAM: u32 = 1; // automatic 0-byte EOF when last delegated SEND handle closes
pub const SEND: u32 = 7; // a0=endpoint handle (SEND), a1=buffer, a2=len; full => EAGAIN
pub const RECV: u32 = 8; // a0=endpoint handle (RECEIVE), a1=buffer, a2=capacity, a3=flags (0 / NONBLOCK)
pub const ENDPOINT_CLOSE: u32 = 9; // a0=endpoint handle
pub const CONSOLE_READ: u32 = 10; // a0=console RX event handle (READ), a1=buffer, a2=capacity (<=32 bytes)
pub const SLEEP: u32 = 11; // a0=relative 100Hz ticks, 1..6000, blocks
pub const IPC_BYTES: usize = 96;
pub const NONBLOCK: u32 = 1;
pub const EAGAIN: u32 = (-11i32) as u32;

/// Optional a5 flag: the allocation's lower half becomes inaccessible; upper half is the stack.
/// Pass the full MEM_ALLOC region and retain it for MEM_FREE after thread exit.
pub const THREAD_STACK_GUARD: u32 = 1 << 8;
pub const THREAD_CREATE: u32 = 12; // a0=entry, a1=stack base, a2=size, a3=arg, a4=priority, a5=affinity (1=HP0, 2=HP1, 3=any)
pub const PROCESS_EXIT: u32 = 13;

pub const MEM_ALLOC: u32 = 14; // a0=requested bytes, a1=MEM_CLASS_* -> a0=base, a1=actual size
pub const MEM_FREE: u32 = 15; // a0=base, a1=exact allocated size
pub const MEM_CLASS_SRAM: u32 = 0; // internal SRAM pool (4 KiB granularity)
pub const MEM_CLASS_PSRAM: u32 = 1; // external 32 MiB AP HEX PSRAM pool (64 KiB MMU page granularity)

pub const CAP_GRANT: u32 = 16; // a0=source handle (GRANT), a1=target PID, a2=subset rights -> peer handle
pub const CAP_REVOKE: u32 = 17; // a0=owner handle (CONTROL) -> revokes all peer grants
pub const MEM_CAP: u32 = 18; // a0=owned region base -> memory capability handle
pub const MEM_GRANT: u32 = 19; // a0=memory handle (GRANT), a1=target PID, a2=R/RW -> peer handle + PMP mapping

/// Capability right bitmasks (mirror `vela_kernel::capability`).
pub const CAP_READ: u32 = 1;
pub const CAP_WRITE: u32 = 2;
pub const CAP_EXECUTE: u32 = 4;
pub const CAP_SEND: u32 = 8;
pub const CAP_RECEIVE: u32 = 16;
pub const CAP_GRANT_RIGHT: u32 = 32;
pub const CAP_WAIT: u32 = 64;
pub const CAP_ACK: u32 = 128;
pub const CAP_CONTROL: u32 = 256;
pub const CAP_PASS_ON_SPAWN: u32 = 512;
/// Unforgeable administrative privilege on a service endpoint (e.g. `sysd` mount/unmount).
pub const CAP_ADMIN: u32 = 1024;
pub const CAP_MOUNT_SD: u32 = 2048;
pub const CAP_MOUNT_SCOPED: u32 = 4096;

pub const IPC_CALL: u32 = 20; // a0=endpoint handle (SEND), a1=req, a2=len, a3=reply buf, a4=cap, a5=timeout ticks
pub const IPC_REPLY: u32 = 21; // a0=single-use reply token, a1=buffer, a2=len
pub const THREAD_PRIORITY: u32 = 22; // a0=own TID, a1=priority 0..ceiling
// 23: reserved (retired SPAWN_HELLO bring-up syscall)
pub const EVENT_WAIT: u32 = 24; // a0=event handle (WAIT | ACK), a1=timeout ticks (0=infinite, 1..=6000)
pub const DMA_COPY: u32 = 25; // a0=DMA channel capability handle (READ|WRITE|WAIT) or legacy len (a1=0), a1=len (4..=2048); block until IRQ
pub const SENTINEL_STATUS: u32 = 26; // a0=Sentinel handle (READ) -> a0=version (0 until READY), a1=epoch
pub const SENTINEL_HELLO: u32 = 27; // a0=Sentinel handle (READ); blocks for ACK, returns sequence
pub const SENTINEL_QUERY: u32 = 28; // a0=Sentinel handle (READ), a1=writable 24B buffer, a2=size
pub const SENTINEL_CONTROL: u32 = 29; // a0=Sentinel handle (CONTROL), a1=0 pause / 1 resume HP heartbeat
pub const SENTINEL_DIAG: u32 = 30; // a0=Sentinel handle (WRITE), a1=code, a2=value; blocking ACK
pub const SENTINEL_LOG: u32 = 31; // a0=Sentinel handle (READ), a1=seq (0 metadata), a2=writable 24B, a3=size
// Metadata: epoch,oldest,newest,overwritten,capacity,clock_hz; a1=received diag notices.
// Record: sequence,type,timestamp_lo,timestamp_hi16,arg0,arg1 (LP ticks since LP startup).

pub const SENTINEL_ARM_WAKE: u32 = 32; // a0=Sentinel handle (WAIT), a1=1..60000ms -> wake token
pub const SENTINEL_WAIT_WAKE: u32 = 33; // a0=Sentinel handle (WAIT), a1=token (0=current) -> a0=token, a1=elapsed ticks
pub const SENTINEL_CANCEL_WAKE: u32 = 34; // a0=Sentinel handle (WAIT), a1=token (0=current) -> ACK or EALREADY
pub const SENTINEL_PREPARE_SLEEP: u32 = 35; // a0=Sentinel handle (WAIT | CONTROL), a1=ms -> wake token
pub const DISPLAY_TEST: u32 = 36; // a0=Display handle (CONTROL), a1=DISPLAY_MODE_*, a2=optional arg -> delay ticks / 0 / -errno
pub const DISPLAY_MODE_STEP: u32 = 0; // advance in-flight display bring-up stage
pub const DISPLAY_MODE_BARS: u32 = 1; // ST7121 MIPI-DSI hardware color bars
pub const DISPLAY_MODE_ORBIT: u32 = 2; // DW-GDMA CH0 64-row Orbit band scanout
pub const DISPLAY_MODE_PIXEL: u32 = 3; // DW-GDMA CH0 single center pixel scanout
pub const DISPLAY_MODE_DIAG: u32 = 4; // Full-screen 1280x720 PSRAM diagnostic artwork
pub const DISPLAY_MODE_BOOT: u32 = 5; // Full-screen 1280x720 PSRAM boot artwork
pub const DISPLAY_MODE_SDCARD_PROBE: u32 = 6; // Verify/provision microSD VELAIMG1 asset bundle
pub const DISPLAY_MODE_OFF: u32 = 7; // Stop DSI/DW-GDMA scanout, disable backlight, release 2 MiB PSRAM framebuffer
// 8: reserved (retired raw SDMMC benchmark)
pub const DISPLAY_MODE_CONSOLE: u32 = 9; // Userspace-owned 720x1280 RGB565 framebuffer: stages 0..2, then DISPLAY_MODE_STEP with a2=PSRAM region base the caller owns (>= DISPLAY_FB_BYTES)
pub const DISPLAY_MODE_BACKLIGHT: u32 = 10; // a2=0..=255 (0 = off); only after bring-up finished, otherwise -EBUSY
pub const DISPLAY_CONSOLE_PREP_CALLS: u32 = 3; // DISPLAY_TEST calls (MODE_CONSOLE, then two STEPs) that run stages 0..2; the next STEP carries the framebuffer
pub const DISPLAY_FB_BYTES: usize = 720 * 1280 * 2;
pub const IPC_REPLY_RECV: u32 = 37; // a0=reply token (0=skip), a1=reply buf, a2=reply len, a3=recv handle, a4=recv buf, a5=recv cap -> a0=len, a1=next token
pub const IRQ_ACK: u32 = 38; // a0=event handle (ACK); clear pending notification and re-arm hardware IRQ source
pub const IRQ_BIND: u32 = 39; // a0=IrqControl handle (CONTROL), a1=irq slot index -> bound event handle
pub const IRQ_UNBIND: u32 = 40; // a0=bound event handle (CONTROL); mask line, wake waiters with -EPIPE, release slot
pub const I2C_TRANSFER: u32 = 41; // a0=I2c bus handle (READ|WRITE), a1=7-bit addr, a2=tx_ptr, a3=tx_len (<=16), a4=rx_ptr, a5=rx_len (<=16) -> 0 / -errno; tx_len=rx_len=0 is an address-only probe (READ): 0=ACK, -ENXIO=NACK, -EIO=bus fault
pub const I2C_MAX_BYTES: usize = 16;
pub const I2C_BUS_SYSTEM: u8 = 0; // Tab5 system bus: GPIO31 SDA / GPIO32 SCL (board sensors, expanders)
pub const I2C_BUS_EXT1: u8 = 1; // Tab5 Ext.Port1: GPIO0 SDA / GPIO1 SCL (Tab5 Keyboard INT = GPIO50)
pub const I2C_BUS_COUNT: u8 = 2;
pub const CLOCK_CONTROL: u32 = 42; // a0=Sentinel handle (CONTROL), a1=FREQ_MODE_* -> a0=active cpu_mhz, a1=active mode
pub const FREQ_MODE_AUTO: u32 = 0; // DVFS idle governor: 180 MHz active, 40 MHz in tickless/prepared sleep
pub const FREQ_MODE_40MHZ: u32 = 1; // Pin 40 MHz XTAL (rejected with -EBUSY while display/DMA active)
pub const FREQ_MODE_180MHZ: u32 = 2; // Pin 180 MHz CPLL
pub const FREQ_MODE_QUERY: u32 = 3; // Query current cpu_mhz and FREQ_MODE_* without changing policy
pub const THREAD_AFFINITY: u32 = 43; // a0=own TID (0=current thread), a1=affinity mask (0=query, 1=HP0, 2=HP1, 3=any) -> a0=affinity, a1=active hart

pub const CONSOLE_LOG: u32 = 44; // a0=ConsoleLog handle (READ), a1=writable buffer, a2=capacity (<=128), a3=byte cursor -> a0=bytes copied, a1=next cursor (bytes overwritten before the cursor are skipped)
pub const CONSOLE_LOG_BYTES: usize = 4096; // kernel ring of everything written to the console

pub const AFFINITY_HP0: u32 = 1; // Pin thread to HP0 (hart 0)
pub const AFFINITY_HP1: u32 = 2; // Pin thread to HP1 (hart 1)
pub const AFFINITY_ANY: u32 = 3; // Allow migration/balancing across HP0 and HP1

pub const IRQ_SLOT_CONSOLE_RX: u32 = 0; // USB Serial/JTAG RX packet interrupt slot (CLIC line 18)
pub const IRQ_SLOT_KBD: u32 = 1; // Tab5 Keyboard INT (GPIO50, active-low level) slot (CLIC line 22)

pub const DMA_CHANNEL_GDMA_AHB_CH1: u32 = 0; // GDMA-AHB channel 1 memory-to-memory copy
pub const DMA_CHANNEL_DW_GDMA_SCANOUT: u32 = 1; // DW-GDMA channel 0 MIPI-DSI video scanout

pub const SD_PARTITION: u32 = 45; // a0=read capability, a1=relative LBA, a2=512-byte dst; dst=0 queries sector count
/// a0=ProcessSpawn capability, a1=ELF, a2=ELF length, a3=argument bytes,
/// a4=argument length, a5=optional pointer to `SpawnCaps` (0 = none) -> PID.
/// Child entry receives `(cap0, arg_ptr, arg_len, cap1, cap2, cap3)`.
pub const SPAWN_IMAGE: u32 = 46;
pub const SPAWN_ARG_MAX: usize = 80;
pub const SPAWN_IMAGE_MAX: usize = 1024 * 1024;
pub const SPAWN_CAPS_MAX: usize = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpawnCap {
    pub handle: u32,
    pub rights: u32,
}

impl SpawnCap {
    pub const EMPTY: Self = Self {
        handle: 0,
        rights: 0,
    };
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SpawnCaps {
    pub count: u32,
    pub caps: [SpawnCap; SPAWN_CAPS_MAX],
}

impl SpawnCaps {
    pub const EMPTY: Self = Self {
        count: 0,
        caps: [SpawnCap::EMPTY; SPAWN_CAPS_MAX],
    };
}

pub const SD_EXPORT: u32 = 47; // a0=Display control, a1=SD_EXPORT_* operation
pub const SD_EXPORT_START: u32 = 0;
pub const SD_EXPORT_POLL: u32 = 1;
pub const SD_EXPORT_STOP: u32 = 2;
pub const SD_EXPORT_START_RW: u32 = 3;
pub const SD_EXPORT_EJECTED: u32 = 2;
pub const SD_PARTITION_EPOCH: u32 = 1; // SD_PARTITION a3 selects media epoch query (a2 must be 0)
pub const SD_PARTITION_WRITE: u32 = 2; // SD_PARTITION a3 selects 512-byte sector write from a2 (requires CAP_WRITE)

/// Like SPAWN_IMAGE, but the caller blocks until the new process has exited.
/// Returns the child PID on completion, or an error if it could not start.
pub const SPAWN_IMAGE_WAIT: u32 = 48;

/// Synchronous RPC with an attached bulk memory window (`a0=endpoint handle (SEND)`,
/// `a1=pointer to IpcBulkCall` -> `a0=reply length`).
/// While the caller blocks in `Wait::Reply`, the server (or a transitive forwardee)
/// may read/write the caller's bulk window via `IPC_BULK_IO` using its reply token.
pub const IPC_CALL_BULK: u32 = 49;
/// Transfer bytes between the server's buffer and the client's bulk window bound to
/// `reply_token`: `a0=reply_token`, `a1=client_offset`, `a2=local_ptr`, `a3=len`,
/// `a4=direction (IPC_BULK_DIR_*)` -> `a0=bytes transferred`.
/// When `a2==0 && a3==0`, returns `a0=bulk_len`, `a1=bulk_flags` without copying.
pub const IPC_BULK_IO: u32 = 50;

pub const IPC_BULK_READ: u32 = 1; // Server may read from the client's bulk buffer.
pub const IPC_BULK_WRITE: u32 = 2; // Server may write into the client's bulk buffer.
pub const IPC_BULK_FORWARD: u32 = 4; // Forward the bulk window bound to `forward_token`.
pub const IPC_BULK_DIR_READ: u32 = 0; // Copy client bulk -> server local buffer.
pub const IPC_BULK_DIR_WRITE: u32 = 1; // Copy server local buffer -> client bulk.
pub const IPC_BULK_MAX: usize = 4 * 1024 * 1024;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IpcBulkCall {
    pub req_ptr: u32,
    pub req_len: u32,
    pub reply_ptr: u32,
    pub reply_cap: u32,
    pub timeout: u32,
    pub bulk_ptr: u32,
    pub bulk_len: u32,
    pub bulk_flags: u32,
    pub forward_token: u32,
}

/// Synchronous RPC with one attached capability (`a0=endpoint handle (SEND)`,
/// `a1=pointer to IpcCapCall` -> `a0=reply length`).
/// No capability slot is allocated in the server unless the server explicitly calls
/// `IPC_ACCEPT_CAP` with the call's reply token.
pub const IPC_CALL_CAP: u32 = 51;
/// Accept a capability attached to an in-flight RPC call or query caller endpoint rights:
/// - `a0=reply_token`, `a1=0`: installs the attached capability into the server's table ->
///   `a0=new handle` (or `-ENOENT` if none attached), `a1=caller endpoint rights`.
/// - `a0=reply_token`, `a1=IPC_ACCEPT_CAP_QUERY`: does not install a capability ->
///   `a0=caller endpoint rights`, `a1=1 if a capability is attached else 0`.
pub const IPC_ACCEPT_CAP: u32 = 52;
/// Start the bundled framebuffer console or join the existing instance; wait for exit.
pub const FBCON_SUPERVISE: u32 = 53;
/// Start or join the bundled keyboard driver and wait for its process to exit.
pub const KBD_SUPERVISE: u32 = 54;
/// Join the boot storage service or start its replacement and wait for exit.
pub const EXT4_SUPERVISE: u32 = 55;
/// Wait for sysd and restart it on the retained namespace endpoint.
pub const SYSD_SUPERVISE: u32 = 56;
/// sysd only: atomically retain (or forget for handle zero) a named SEND endpoint.
pub const SYSD_SAVE_ENDPOINT: u32 = 57; // a0=handle, a1=key, a2=length
pub const AUDIO_PROBE: u32 = 59; // sysd-only, a0 = AUDIO_*, returns probe status
pub const AUDIO_STATUS: u32 = 0;
pub const AUDIO_TONE: u32 = 1; // 256fs MCLK
pub const AUDIO_CODEC_STATE: u32 = 3; // ratio, mute, power, amp pin config (bits 24-26)
pub const AUDIO_SAMPLE_RATE: u32 = 4; // measured LRCLK in Hz
/// Exclusive 16 kHz PCM16LE mono stream, owned by the calling process.
/// PUSH takes a1=PCM bytes pointer, a2=byte length, a3=1 for final block.
/// POLL returns 1 after draining the final block, 0 while pending.
pub const AUDIO_STREAM: u32 = 60;
pub const AUDIO_OPEN: u32 = 0;
pub const AUDIO_PUSH: u32 = 1;
pub const AUDIO_POLL: u32 = 2;
pub const AUDIO_CLOSE: u32 = 3;
pub const AUDIO_PCM_BYTES: usize = 1024;
pub const AUDIO_STREAM_STATS: u32 = 5; // AUDIO_PROBE selector: last drained stream's frame count
/// sysd only: recover a fresh SEND handle and copy its zero-padded key to a1.
pub const SYSD_LOAD_ENDPOINT: u32 = 58; // a0=slot, zero result means empty
pub const SYSD_RECOVERY_SLOTS: usize = 7;
pub const SYSD_KEY_BYTES: usize = 32;
pub const IPC_ACCEPT_CAP_QUERY: u32 = 1;
/// Query call metadata, retaining CAP_MOUNT_SCOPED only for an exact match
/// with the calling process's spawn-time key (a2=path, a3=length).
pub const IPC_QUERY_MOUNT_PATH: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct IpcCapCall {
    pub req_ptr: u32,
    pub req_len: u32,
    pub reply_ptr: u32,
    pub reply_cap: u32,
    pub timeout: u32,
    pub cap_handle: u32,
    pub cap_rights: u32,
}

/// Per HP hart: usable bytes, deepest observed write bytes, untouched bytes, guard intact.
pub const STATS_KERNEL_STACKS: u32 = 9;
pub const STATS_KERNEL_STACKS_BYTES: usize = 32;

/// SD_PARTITION a3: read a4 sectors (1..=8) into a2, partition-relative a1.
pub const SD_PARTITION_READ_BATCH: u32 = 3;

/// HP0 timer window: a3=sequence, a4=1 starts a window, 0 reads it.
/// Returns sequence, sample count, max full delay (16 MHz ticks), SYSTIMER u64.
/// A stale cursor (over 64 samples old) returns EOVERFLOW.
pub const STATS_IRQ_WINDOW: u32 = 10;
pub const STATS_IRQ_WINDOW_BYTES: usize = 20;

/// Cumulative u64 read-path counters: SD driver ticks, SD-to-user copy ticks,
/// IPC_BULK_IO copy ticks (all 16 MHz), SD read calls, IPC_BULK_IO copy calls.
pub const STATS_READ_PROFILE: u32 = 11;
pub const STATS_READ_PROFILE_BYTES: usize = 40;

/// SD_PARTITION a3: copy partition sectors from the private DMA buffer into a
/// delegated writable bulk window. a2=live server reply token, a4=1..=4096
/// bytes, a5=window byte offset, a1=first partition-relative sector.
/// Reads ceil(a4/512) sectors but copies exactly a4 bytes. Requires SD READ.
pub const SD_PARTITION_READ_BULK: u32 = 4;

/// SD_PARTITION a3: write a4 sectors (1..=8) from readable a2,
/// partition-relative a1. Requires SD WRITE. Kernel copies into private DMA SRAM.
pub const SD_PARTITION_WRITE_BATCH: u32 = 5;
pub const SD_PARTITION_BATCH_MAX_SECTORS: u32 = 8;

/// Validate the whole partition-relative batch before copying or issuing IO.
pub const fn sd_partition_batch_bytes(first: u32, sectors: u32, partition: u32) -> Option<usize> {
    if sectors == 0 || sectors > SD_PARTITION_BATCH_MAX_SECTORS {
        return None;
    }
    match first.checked_add(sectors) {
        Some(end) if end <= partition => Some(sectors as usize * 512),
        _ => None,
    }
}

/// Opt-in timing bit in SD_PARTITION a3 (read modes only) or IPC_BULK_IO a4.
/// Call counters remain cumulative; timing sums cover flagged operations.
pub const IO_PROFILE: u32 = 1 << 31;

#[cfg(test)]
mod sd_batch_tests {
    use super::*;
    #[test]
    fn partition_batches_reject_overflow_and_crossing_the_end() {
        assert_eq!(sd_partition_batch_bytes(0, 8, 8), Some(4096));
        assert_eq!(sd_partition_batch_bytes(7, 1, 8), Some(512));
        for (first, count, size) in [
            (0, 0, 8),
            (0, 9, 16),
            (1, 8, 8),
            (8, 1, 8),
            (0, 1, 0),
            (u32::MAX, 1, u32::MAX),
            (u32::MAX - 3, 8, u32::MAX),
        ] {
            assert_eq!(sd_partition_batch_bytes(first, count, size), None);
        }
        assert_eq!(
            sd_partition_batch_bytes(u32::MAX - 8, 8, u32::MAX),
            Some(4096)
        );
    }
}
