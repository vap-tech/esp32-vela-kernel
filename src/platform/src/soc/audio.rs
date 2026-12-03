//! I2S1 playback on P4 rev1.3, using the XTAL40 divider and AHB GDMA TX0.
//! Clock and DMA sequences verified in the local esp32-p4 reference HAL
//! (MIT, copyright 2026 Vitalii Petrenko). Board routing lives in board/audio.rs.
use crate::pac::{read, write};

const I2S: usize = 0x500c_7000;
const DMA: usize = 0x5008_5000;
const CLOCK: usize = 0x500e_6000;
const GPIO: usize = 0x500e_0000;
const DIRECT: usize = 0x4000_0000;
const TX_CONF: u32 = (1 << 12) | (1 << 13) | (1 << 14) | (1 << 15) | (1 << 19) | (1 << 30);
const DMA_CONF: u32 = (1 << 3) | (1 << 4) | (1 << 5);
const PINS: [(usize, u32); 4] = [(26, 34), (29, 33), (27, 31), (30, 32)];

#[repr(C, align(64))]
struct Aligned([u32; 16]);

// CPU only accesses these through the uncached alias. DMA sees bus addresses.
static mut TONE: Aligned = Aligned([0; 16]);
static mut DESCRIPTOR: Aligned = Aligned([0; 16]);

unsafe fn modify(addr: usize, clear: u32, set: u32) {
    unsafe { write(addr, (read(addr) & !clear) | set) };
}

unsafe fn wait_mask(addr: usize, mask: u32, desired: u32) -> bool {
    (0..4096).any(|_| unsafe { read(addr) } & mask == desired)
}

/// Start a quiet 1 kHz PCM16 tone on both channels at 16 kHz.
/// # Safety
/// Caller owns I2S1, GPIO26/27/29/30, AHB GDMA TX0, and DMA buffers under the runtime lock.
/// Called with interrupts masked. Amplifier disabled until clocks are running.
pub unsafe fn start_tone(mclk_128: bool) -> bool {
    let bclk_div = if mclk_128 { 4 } else { 8 };
    let tx_conf = TX_CONF | ((bclk_div - 1) << 21);
    let (n, x, y) = if mclk_128 { (19, 1, 2) } else { (9, 3, 4) };
    let descriptor = &raw mut DESCRIPTOR as usize;
    let data = &raw mut TONE as usize;
    const WAVE: [i16; 16] = [
        0, 1567, 2896, 3784, 4096, 3784, 2896, 1567, 0, -1567, -2896, -3784, -4096, -3784, -2896,
        -1567,
    ];
    unsafe {
        modify(CLOCK + 0x1c, 0, 1 << 15);
        modify(0x5011_1040, 0, 1 << 11);
        modify(CLOCK + 0xc8, 0, 1 << 5);
        modify(CLOCK + 0xc8, 1 << 5, 0);
        modify(CLOCK + 0x54, 3 << 29, 1 << 28); // XTAL40
        // Program a small divider first. The final divider is 19 + 17/32
        // (2.048 MHz) or 9 + 49/64 (4.096 MHz), both giving 16 kHz LRCLK.
        modify(CLOCK + 0x58, 255, 2);
        modify(CLOCK + 0x5c, 1 << 9, 0);
        modify(CLOCK + 0x58, 511 << 17, 1 << 17);
        modify(CLOCK + 0x5c, 511, 0);
        modify(CLOCK + 0x58, 511 << 8, 0);
        modify(CLOCK + 0x5c, 0, 1 << 9);
        modify(CLOCK + 0x5c, 511, 15);
        modify(CLOCK + 0x58, 511 << 17, y << 17);
        modify(CLOCK + 0x58, 511 << 8, x << 8);
        modify(CLOCK + 0x58, 255, n);
        modify(CLOCK + 0x5c, 0, 1 << 10);
        write(I2S + 0x24, tx_conf | 3);
        write(I2S + 0x24, tx_conf);
        write(I2S + 0x2c, 15 | (15 << 14) | (15 << 19) | (15 << 27));
        write(I2S + 0x54, 3 | (1 << 16));
        for reg in [0x40, 0x5c, 0x68, 0x14] {
            write(I2S + reg, 0);
        }
        write(I2S + 0x18, u32::MAX);
        for (pin, signal) in PINS {
            write(GPIO + 0x28, 1 << pin);
            modify(GPIO + 0x74 + pin * 4, 1 << 2, 0);
            write(GPIO + 0x558 + pin * 4, signal | (1 << 10));
            modify(
                0x500e_1004 + pin * 4,
                (7 << 12) | (1 << 7) | (1 << 8),
                (1 << 12) | (1 << 9),
            );
            write(GPIO + 0x24, 1 << pin);
        }
        modify(CLOCK + 0x18, 0, 1 << 3);
        modify(DMA + 0x64, 0, 1 << 3);
        write(DMA + 0xe0, 1);
        write(DMA + 0xd0, 1);
        write(DMA + 0xd0, DMA_CONF);
        write(DMA + 0xd4, 1 << 12); // Check OWN; no writeback on cyclic tone.
        write(DMA + 0x38, 0);
        write(DMA + 0x3c, u32::MAX);
        write(DMA + 0xfc, 1);
        write(DMA + 0x100, 4); // I2S1
        if !wait_mask(DMA + 0xe0, 8, 8) {
            return false;
        }
        for (i, sample) in WAVE.into_iter().enumerate() {
            let word = u32::from((sample * 2) as u16);
            write(data + DIRECT + 4 * i, word | (word << 16));
        }
        write(descriptor + DIRECT, (1 << 31) | (1 << 30) | (64 << 12) | 64);
        write(descriptor + DIRECT + 4, data as u32);
        write(descriptor + DIRECT + 8, descriptor as u32);
        core::arch::asm!("fence iorw, iorw", options(nostack));
        write(DMA + 0x3b8, descriptor as u32);
        write(I2S + 0x74, 1 << 31);
        write(I2S + 0x78, 1 << 31);
        write(DMA + 0xe0, 2);
        write(I2S + 0x24, tx_conf | (1 << 8));
        if !wait_mask(I2S + 0x24, 1 << 8, 0) {
            return false;
        }
        write(I2S + 0x24, tx_conf | 4);
        true
    }
}

/// # Safety
/// Same ownership as start_tone. Disable the amplifier first.
pub unsafe fn stop() {
    unsafe {
        write(I2S + 0x24, TX_CONF);
        write(DMA + 0xe0, 1);
        if !wait_mask(DMA + 0xe0, 8, 8) {
            write(DMA + 0xd0, 1);
            write(DMA + 0xd0, DMA_CONF);
        }
        for (pin, _) in PINS {
            write(GPIO + 0x28, 1 << pin);
        }
        modify(CLOCK + 0x54, 1 << 28, 0);
    }
}

/// # Safety
/// Called only after I2S and DMA clocks are enabled.
pub unsafe fn status() -> u32 {
    unsafe { read(DMA + 0x30) & 0x3f }
}

/// Inspect the actual output pads for activity. Bits 0..3 are data, WS, BCLK, MCLK.
/// # Safety
/// Same ownership as start_tone. Pins must have pad input enabled.
pub unsafe fn pad_edges() -> u32 {
    let initial = unsafe { read(GPIO + 0x3c) };
    let mut changed = 0;
    for _ in 0..1024 {
        changed |= unsafe { read(GPIO + 0x3c) } ^ initial;
    }
    PINS.into_iter().enumerate().fold(0, |mask, (i, (pin, _))| {
        mask | (((changed >> pin) & 1) << i)
    })
}

/// Measure LRCLK at the pad using 16 periods and the 16 MHz system counter.
/// # Safety
/// Caller owns the pad and system timer snapshot registers with IRQs masked.
pub unsafe fn sample_rate() -> Option<u32> {
    let edge = || unsafe {
        wait_mask(GPIO + 0x3c, 1 << 29, 0) && wait_mask(GPIO + 0x3c, 1 << 29, 1 << 29)
    };
    if !edge() {
        return None;
    }
    let start = unsafe { super::timer::counter_16mhz()? };
    for _ in 0..16 {
        if !edge() {
            return None;
        }
    }
    let elapsed = unsafe { super::timer::counter_16mhz()? }.checked_sub(start)?;
    if elapsed == 0 {
        return None;
    }
    Some((256_000_000 / elapsed) as u32)
}
