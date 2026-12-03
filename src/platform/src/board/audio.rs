//! Tab5 ES8388 DAC and PI4IOE5V6408 speaker enable, on the system I2C bus.
//! Routing and DAC configuration reference: M5Unified::_speaker_enabled_cb_tab5
//! (MIT, https://github.com/m5stack/M5Unified). Playback only.
use crate::{soc::audio, syscall};
use vela_kernel::errno::Errno;

const SPEAKER: u8 = 1 << 1;
const CODEC: u8 = 0x10;

pub struct Audio {
    deadline: Option<u64>,
    last: u32,
}

impl Audio {
    pub const fn new() -> Self {
        Self {
            deadline: None,
            last: 0,
        }
    }

    pub const fn active(&self) -> bool {
        self.deadline.is_some()
    }

    /// # Safety
    /// Kernel owns I2S1, GDMA TX0, and system I2C under the runtime lock. IRQs masked.
    pub unsafe fn command(&mut self, command: u32, now: u64) -> Result<u32, Errno> {
        match command {
            syscall::AUDIO_STATUS => Ok(self.last | if self.active() { 1 << 16 } else { 0 }),
            syscall::AUDIO_TONE if self.active() => Err(Errno::Ebusy),
            syscall::AUDIO_TONE => unsafe {
                self.last = 0;
                amplifier(false)?;
                if !audio::start_tone() {
                    audio::stop();
                    return Err(Errno::Eio);
                }
                if let Err(error) = enable_codec() {
                    let _ = amplifier(false);
                    audio::stop();
                    return Err(error);
                }
                self.deadline = Some(now.saturating_add(35));
                Ok(0)
            },
            _ => Err(Errno::Einval),
        }
    }

    /// # Safety
    /// Same ownership as command. Called on HP0 at the scheduler tick.
    pub unsafe fn tick(&mut self, now: u64) {
        let Some(deadline) = self.deadline else {
            return;
        };
        unsafe {
            self.last |= audio::status();
            if now >= deadline {
                self.last |= audio::pad_edges() << 8;
                if amplifier(false).is_err() {
                    self.last |= 1 << 17;
                }
                for (reg, value) in [(25, 0x24), (4, 0xc0), (2, 0xff)] {
                    if codec(reg, value).is_err() {
                        self.last |= 1 << 17;
                    }
                }
                audio::stop();
                self.deadline = None;
            }
        }
    }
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

unsafe fn enable_codec() -> Result<(), Errno> {
    // Slave Philips I2S, 16-bit, 256fs. ADC down. DAC attenuated by 18 dB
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
        (24, 2),
        (25, 0x24),
        (26, 36),
        (27, 36),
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
    unsafe {
        amplifier(true)?;
        codec(25, 0x20)
    }
}
