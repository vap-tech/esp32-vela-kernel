//! Tab5 ES8388 DAC and PI4IOE5V6408 speaker enable, on the system I2C bus.
//! Routing and DAC configuration reference: M5Unified::_speaker_enabled_cb_tab5
//! (MIT, https://github.com/m5stack/M5Unified). Playback only.
use crate::{soc::audio, syscall};
use vela_kernel::errno::Errno;

const SPEAKER: u8 = 1 << 1;
const CODEC: u8 = 0x10;

#[derive(Clone, Copy)]
enum Phase {
    Idle,
    Priming(u64),
    Playing(u64),
}

pub struct Audio {
    phase: Phase,
    last: u32,
    codec_state: u32,
    sample_rate: u32,
}

impl Audio {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Idle,
            last: 0,
            codec_state: 0,
            sample_rate: 0,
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
            syscall::AUDIO_TONE | syscall::AUDIO_TONE_256 if self.active() => Err(Errno::Ebusy),
            syscall::AUDIO_TONE | syscall::AUDIO_TONE_256 => unsafe {
                self.last = 0;
                self.codec_state = 0;
                self.sample_rate = 0;
                let mclk_128 = command == syscall::AUDIO_TONE;
                amplifier(false)?;
                if !audio::start_tone(mclk_128) {
                    audio::stop();
                    return Err(Errno::Eio);
                }
                if let Err(error) = configure_codec(mclk_128) {
                    self.stop();
                    return Err(error);
                }
                self.phase = Phase::Priming(now.saturating_add(5));
                Ok(0)
            },
            _ => Err(Errno::Einval),
        }
    }

    /// # Safety
    /// Same ownership as command. Called on HP0 at the scheduler tick.
    pub unsafe fn tick(&mut self, now: u64) {
        if !self.active() {
            return;
        }
        unsafe {
            self.last |= audio::status();
            match self.phase {
                Phase::Priming(until) if now >= until => {
                    self.last |= audio::pad_edges() << 8;
                    self.sample_rate = audio::sample_rate().unwrap_or(0);
                    match amplifier(true)
                        .and_then(|()| codec(25, 0x20))
                        .and_then(|()| readback())
                    {
                        Ok(state) => {
                            self.codec_state = state;
                            self.phase = Phase::Playing(now.saturating_add(140));
                        }
                        Err(_) => {
                            self.last |= 1 << 18;
                            self.stop();
                        }
                    }
                }
                Phase::Playing(until) if now >= until => self.stop(),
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

unsafe fn configure_codec(mclk_128: bool) -> Result<(), Errno> {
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
        (24, if mclk_128 { 0 } else { 2 }),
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
