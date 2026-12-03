//! Tab5 ES8388 DAC and PI4IOE5V6408 speaker enable, on the system I2C bus.
//! Routing and DAC configuration reference: M5Unified::_speaker_enabled_cb_tab5
//! (MIT, https://github.com/m5stack/M5Unified). Playback only.
use crate::{soc::audio, syscall};
use vela_kernel::{errno::Errno, id::Pid};

const SPEAKER: u8 = 1 << 1;
const CODEC: u8 = 0x10;

#[derive(Clone, Copy)]
enum Phase {
    Idle,
    Priming(u64),
    Playing(u64),
    Streaming,
    Draining(u64),
}

struct Stream {
    owner: Pid,
    submitted: usize,
    completed: usize,
    frames: u32,
    final_block: bool,
    lease: u64,
    result: Result<(), Errno>,
}

const STREAM_LEASE_TICKS: u64 = 150;
const DMA_ERRORS: u32 = (1 << 2) | (1 << 4) | (1 << 5);

pub struct Audio {
    phase: Phase,
    last: u32,
    codec_state: u32,
    sample_rate: u32,
    stream: Option<Stream>,
    drained_frames: u32,
}

impl Audio {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Idle,
            last: 0,
            codec_state: 0,
            sample_rate: 0,
            stream: None,
            drained_frames: 0,
        }
    }

    pub const fn active(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }

    /// # Safety
    /// Kernel owns I2S1, GDMA TX0, and system I2C under the runtime lock. IRQs masked.
    pub unsafe fn command(&mut self, command: u32, now: u64) -> Result<u32, Errno> {
        match command {
            syscall::AUDIO_STATUS => Ok(self.last | if self.active() { 1 << 16 } else { 0 }),
            syscall::AUDIO_CODEC_STATE => Ok(self.codec_state),
            syscall::AUDIO_SAMPLE_RATE => Ok(self.sample_rate),
            syscall::AUDIO_STREAM_STATS => Ok(self.drained_frames),
            syscall::AUDIO_TONE if self.active() || self.stream.is_some() => Err(Errno::Ebusy),
            syscall::AUDIO_TONE => unsafe {
                self.begin(true, now)?;
                Ok(0)
            },
            _ => Err(Errno::Einval),
        }
    }

    unsafe fn begin(&mut self, tone: bool, now: u64) -> Result<(), Errno> {
        self.last = 0;
        self.codec_state = 0;
        self.sample_rate = 0;
        unsafe {
            amplifier(false)?;
            if !audio::start(tone) {
                audio::stop();
                return Err(Errno::Eio);
            }
            if let Err(error) = configure_codec() {
                self.stop();
                return Err(error);
            }
        }
        self.phase = Phase::Priming(now.saturating_add(5));
        Ok(())
    }

    /// # Safety
    /// Same peripheral ownership as command.
    pub unsafe fn open(&mut self, owner: Pid, now: u64) -> Result<u32, Errno> {
        if self.active() || self.stream.is_some() {
            return Err(Errno::Ebusy);
        }
        unsafe {
            audio::reset_ring();
            self.begin(false, now)?;
        }
        self.drained_frames = 0;
        self.stream = Some(Stream {
            owner,
            submitted: 0,
            completed: 0,
            frames: 0,
            final_block: false,
            lease: now.saturating_add(STREAM_LEASE_TICKS),
            result: Ok(()),
        });
        Ok(0)
    }

    fn owner_stream(&mut self, owner: Pid) -> Result<&mut Stream, Errno> {
        self.stream
            .as_mut()
            .filter(|s| s.owner == owner)
            .ok_or(Errno::Eperm)
    }

    /// # Safety
    /// Same ownership as command. PCM is a kernel-owned checked copy.
    pub unsafe fn push(
        &mut self,
        owner: Pid,
        pcm: &[u8],
        last: bool,
        now: u64,
    ) -> Result<u32, Errno> {
        let stream = self.owner_stream(owner)?;
        stream.result?;
        if stream.final_block
            || pcm.is_empty()
            || pcm.len() > audio::PCM_BYTES
            || !pcm.len().is_multiple_of(2)
            || (!last && pcm.len() != audio::PCM_BYTES)
        {
            return Err(Errno::Einval);
        }
        if stream.submitted - stream.completed == audio::SLOTS {
            return Err(Errno::Eagain);
        }
        let frames = stream
            .frames
            .checked_add((pcm.len() / 2) as u32)
            .ok_or(Errno::Eoverflow)?;
        // SAFETY: this slot is either unsubmitted or already released by DMA.
        unsafe { audio::enqueue(stream.submitted % audio::SLOTS, pcm, last) };
        stream.submitted += 1;
        stream.frames = frames;
        stream.final_block = last;
        stream.lease = now.saturating_add(STREAM_LEASE_TICKS);
        Ok(0)
    }

    pub fn poll(&mut self, owner: Pid) -> Result<u32, Errno> {
        self.owner_stream(owner)?.result?;
        Ok(u32::from(!self.active()))
    }

    /// # Safety
    /// Same ownership as command.
    pub unsafe fn close(&mut self, owner: Pid) -> Result<u32, Errno> {
        self.owner_stream(owner)?;
        if self.active() {
            unsafe { self.stop() };
        }
        self.stream = None;
        Ok(0)
    }

    /// # Safety
    /// Same ownership as command.
    pub unsafe fn close_if_owner(&mut self, owner: Pid) {
        if self.stream.as_ref().is_some_and(|s| s.owner == owner) {
            let _ = unsafe { self.close(owner) };
        }
    }

    /// # Safety
    /// Same ownership as command. Called on HP0 at the scheduler tick.
    pub unsafe fn tick(&mut self, now: u64) {
        if self.stream.as_ref().is_some_and(|s| now >= s.lease) {
            if self.active() {
                self.last |= 1 << 19;
                unsafe { self.stop() };
            }
            self.stream = None;
        }
        if !self.active() {
            return;
        }
        unsafe {
            self.last |= audio::status();
            match self.phase {
                Phase::Priming(until) if now >= until => {
                    let stream = self.stream.is_some();
                    if self
                        .stream
                        .as_ref()
                        .is_some_and(|s| s.submitted < audio::SLOTS && !s.final_block)
                    {
                        return;
                    }
                    self.last |= audio::pad_edges() << 8;
                    self.sample_rate = audio::sample_rate().unwrap_or(0);
                    let start = amplifier(true)
                        .and_then(|()| codec(25, 0x20))
                        .and_then(|()| readback());
                    match start {
                        Ok(state) if !stream || audio::start_ring() => {
                            self.codec_state = state;
                            self.phase = if stream {
                                Phase::Streaming
                            } else {
                                Phase::Playing(now.saturating_add(140))
                            };
                        }
                        _ => {
                            self.last |= 1 << 18;
                            if let Some(stream) = &mut self.stream {
                                stream.result = Err(Errno::Eio);
                            }
                            self.stop();
                        }
                    }
                }
                Phase::Streaming => {
                    let stream = self.stream.as_mut().unwrap();
                    while stream.completed < stream.submitted
                        && audio::released(stream.completed % audio::SLOTS)
                    {
                        stream.completed += 1;
                    }
                    let status = audio::status();
                    if status & DMA_ERRORS != 0 {
                        stream.result = Err(Errno::Eio);
                        self.stop();
                    } else if stream.final_block
                        && stream.completed == stream.submitted
                        && audio::finished((stream.submitted - 1) % audio::SLOTS)
                    {
                        self.drained_frames = stream.frames;
                        self.phase = Phase::Draining(now.saturating_add(1));
                    }
                }
                Phase::Playing(until) | Phase::Draining(until) if now >= until => self.stop(),
                _ => {}
            }
        }
    }

    unsafe fn stop(&mut self) {
        unsafe {
            if amplifier(false).is_err() {
                self.last |= 1 << 17;
            }
            for (reg, value) in [(25, 0x24), (4, 0xc0), (2, 0xff)] {
                if codec(reg, value).is_err() {
                    self.last |= 1 << 17;
                }
            }
            audio::stop();
        }
        self.phase = Phase::Idle;
    }
}

// Read the configured route while the DAC and amplifier are active.
unsafe fn readback() -> Result<u32, Errno> {
    let get =
        |addr, reg| unsafe { super::BUS.transfer(addr, &[reg], true) }.map_err(|_| Errno::Eio);
    let ratio = get(CODEC, 24)?;
    let mute = get(CODEC, 25)?;
    let power = get(CODEC, 4)?;
    let direction = get(0x43, 3)?;
    let output = get(0x43, 5)?;
    let hiz = get(0x43, 7)?;
    Ok(u32::from(ratio)
        | (u32::from(mute) << 8)
        | (u32::from(power) << 16)
        | (u32::from(direction & SPEAKER != 0) << 24)
        | (u32::from(output & SPEAKER != 0) << 25)
        | (u32::from(hiz & SPEAKER == 0) << 26))
}

unsafe fn amplifier(enable: bool) -> Result<(), Errno> {
    unsafe {
        if !enable {
            super::change(0x05, SPEAKER, 0).map_err(|_| Errno::Eio)?;
            super::change(0x07, SPEAKER, 0).map_err(|_| Errno::Eio)?;
            super::change(0x03, SPEAKER, SPEAKER).map_err(|_| Errno::Eio)?;
        } else {
            super::change(0x05, SPEAKER, SPEAKER).map_err(|_| Errno::Eio)?;
        }
    }
    Ok(())
}

unsafe fn codec(reg: u8, value: u8) -> Result<(), Errno> {
    unsafe { super::BUS.transfer(CODEC, &[reg, value], false) }.map_err(|_| Errno::Eio)?;
    Ok(())
}

unsafe fn configure_codec() -> Result<(), Errno> {
    // Slave Philips I2S, 16-bit. ADC down. DAC attenuated by 6 dB
    // and both mixers routed to their analog outputs.
    for (reg, value) in [
        (0, 0x80),
        (0, 0x00),
        (0, 0x0e),
        (1, 0x00),
        (2, 0x0a),
        (3, 0xff),
        (4, 0x3c),
        (5, 0),
        (6, 0),
        (7, 0x7c),
        (8, 0),
        (23, 0x18),
        (24, 2), // 256fs: confirmed audible on Tab5.
        (25, 0x24),
        (26, 12),
        (27, 12),
        (28, 8),
        (29, 0),
        (38, 0),
        (39, 0xb8),
        (42, 0xb8),
        (43, 8),
        (45, 0),
        (46, 0x21),
        (47, 0x21),
        (48, 0x21),
        (49, 0x21),
    ] {
        unsafe { codec(reg, value)? };
    }
    Ok(())
}
