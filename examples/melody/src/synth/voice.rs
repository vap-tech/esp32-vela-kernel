use super::Preset;

const NYQUIST: u32 = 1 << 31;

pub(super) fn note(preset: Preset, output: &mut [u8], step: u32, seed: u32, velocity: u8) {
    if step >= NYQUIST || output.is_empty() {
        return;
    }
    match preset {
        Preset::Pluck | Preset::Duet if step <= NYQUIST / 4 => pluck(output, step, seed, velocity),
        Preset::Pluck | Preset::Duet | Preset::Keys => keys::<false>(output, step, velocity),
        Preset::Triangle => {
            let mut phase = 0u32;
            write_note::<false>(output, 80, 80, velocity, |_| {
                let t = (phase >> 20) as i32;
                phase = phase.wrapping_add(step);
                (t.min(4095 - t) - 1024) * 4
            });
        }
    }
}

fn write_note<const MIX: bool>(
    output: &mut [u8],
    attack: usize,
    release: usize,
    velocity: u8,
    mut signal: impl FnMut(usize) -> i32,
) {
    let count = output.len() / 2;
    for (i, dst) in output.chunks_exact_mut(2).enumerate() {
        let start = (i.min(attack) * 256 / attack) as i32;
        let end = ((count - 1 - i).min(release) * 256 / release) as i32;
        let gain = start.min(end) * i32::from(velocity);
        let signal = signal(i) * gain / (256 * 80);
        let prior = if MIX {
            i32::from(i16::from_le_bytes([dst[0], dst[1]]))
        } else {
            0
        };
        let sample = (signal + prior).clamp(-32768, 32767) as i16;
        dst.copy_from_slice(&sample.to_le_bytes());
    }
}

fn pluck(output: &mut [u8], step: u32, mut seed: u32, velocity: u8) {
    // Karplus–Strong: noise excites a delayed feedback loop with a
    // two-tap low-pass filter. The filter contributes half a sample of delay.
    // Interpolate the fractional remainder so short strings stay in tune.
    let delay_q8 = ((1u64 << 40) / u64::from(step)) as usize - 128;
    let length = delay_q8.div_ceil(256);
    let mix = (length * 256 - delay_q8) as i32;
    // At 16 kHz even MIDI pitch zero needs fewer than 2048 samples of delay.
    let mut ring = [0i16; 2048];
    let ring = &mut ring[..length];
    let mut sum = 0i32;
    for sample in ring.iter_mut() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((seed >> 16) as i16) / 3;
        *sample = noise;
        sum += i32::from(noise);
    }
    let mean = sum / length as i32;
    for sample in ring.iter_mut() {
        *sample = (i32::from(*sample) - mean) as i16;
    }
    let mut pos = 0;
    let mut previous = i32::from(ring[length - 1]);
    write_note::<false>(output, 48, 192, velocity, |_| {
        let next = if pos + 1 == length { 0 } else { pos + 1 };
        let tap = (i32::from(ring[pos]) * (256 - mix) + i32::from(ring[next]) * mix) / 256;
        ring[pos] = ((tap + previous) * 1008 / 2048) as i16;
        previous = tap;
        pos = next;
        tap
    });
}

pub(super) fn mix_keys(output: &mut [u8], step: u32, velocity: u8) {
    keys::<true>(output, step, velocity);
}

fn keys<const MIX: bool>(output: &mut [u8], step: u32, velocity: u8) {
    let mut phase = 0u32;
    let second = step < NYQUIST / 2;
    let third = step < NYQUIST / 3;
    write_note::<MIX>(output, 96, 240, velocity, |i| {
        let mut sample = sine(phase) * 5 / 4;
        // Upper harmonics fade sooner than the fundamental.
        if second {
            sample += sine(phase.wrapping_mul(2)) * (2400 - i.min(2400) as i32) / 7200;
        }
        if third {
            sample += sine(phase.wrapping_mul(3)) * (1200 - i.min(1200) as i32) / 7200;
        }
        phase = phase.wrapping_add(step);
        sample
    });
}

fn sine(phase: u32) -> i32 {
    // 256 points around the cycle, stored as a mirrored Q12 quarter wave.
    let index = (phase >> 24) as usize;
    let quarter = index & 63;
    let sample = SINE[if index & 64 == 0 {
        quarter
    } else {
        64 - quarter
    }];
    if index & 128 == 0 {
        i32::from(sample)
    } else {
        -i32::from(sample)
    }
}

const SINE: [i16; 65] = [
    0, 101, 201, 301, 401, 501, 601, 700, 799, 897, 995, 1092, 1189, 1285, 1380, 1474, 1567, 1660,
    1751, 1842, 1931, 2019, 2106, 2191, 2276, 2359, 2440, 2520, 2598, 2675, 2751, 2824, 2896, 2967,
    3035, 3102, 3166, 3229, 3290, 3349, 3406, 3461, 3513, 3564, 3612, 3659, 3703, 3745, 3784, 3822,
    3857, 3889, 3920, 3948, 3973, 3996, 4017, 4036, 4052, 4065, 4076, 4085, 4091, 4095, 4096,
];
