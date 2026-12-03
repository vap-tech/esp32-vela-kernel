#![no_std]

pub const FRAME_BYTES: usize = 640; // 20 ms of mono PCM16LE at 16 kHz.
const FEATURES: usize = 8;
const HIDDEN: usize = 12;
const MAGIC: &[u8] = b"VAD1";
const HIDDEN_BYTES: usize = 2 * HIDDEN * (FEATURES + 1);
const OUTPUT_BYTES: usize = 2 * (HIDDEN + 1);
pub const MODEL_BYTES: usize = 4 + HIDDEN_BYTES + OUTPUT_BYTES;

pub struct Model<'a> {
    hidden: &'a [u8],
    output: &'a [u8],
}

impl<'a> Model<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() != MODEL_BYTES || !bytes.starts_with(MAGIC) {
            return None;
        }
        if bytes[MAGIC.len()..]
            .chunks_exact(2)
            .any(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs() > 4096)
        {
            return None;
        }
        let (hidden, output) = bytes[MAGIC.len()..].split_at(HIDDEN_BYTES);
        Some(Self { hidden, output })
    }

    pub fn speech(&self, frame: &[u8; FRAME_BYTES]) -> bool {
        let input = features(frame);
        let mut hidden = [0; HIDDEN];
        for (value, row) in hidden
            .iter_mut()
            .zip(self.hidden.chunks_exact(2 * (FEATURES + 1)))
        {
            // Weights use Q8. Keep activations in the same units as input.
            *value = (dot(row, &input) / 256).max(0);
        }
        dot(self.output, &hidden) > 0
    }
}

fn dot(row: &[u8], input: &[i32]) -> i32 {
    row.chunks_exact(2)
        .map(|pair| i32::from(i16::from_le_bytes([pair[0], pair[1]])))
        .zip(input.iter().copied().chain([32]))
        .map(|(weight, value)| weight * value)
        .sum()
}

// Approximate 4 * log2(value + 1), including two fractional bits.
fn level(value: u32) -> i32 {
    let v = value + 1;
    let exponent = v.ilog2();
    let fraction = ((u64::from(v) << 2) >> exponent) as i32 - 4;
    4 * exponent as i32 + fraction
}

pub fn features(frame: &[u8; FRAME_BYTES]) -> [i32; FEATURES] {
    const LAGS: [usize; 7] = [1, 2, 4, 8, 16, 32, 64];
    let mut previous = [0; 64];
    let mut magnitude = 0;
    let mut changes = [0; LAGS.len()];
    for (i, pair) in frame.chunks_exact(2).enumerate() {
        let sample = i32::from(i16::from_le_bytes([pair[0], pair[1]]));
        magnitude += sample.unsigned_abs();
        for (total, lag) in changes.iter_mut().zip(LAGS) {
            if i >= lag {
                *total += (sample - previous[(i - lag) % previous.len()]).unsigned_abs();
            }
        }
        previous[i % previous.len()] = sample;
    }
    let count = (FRAME_BYTES / 2) as u32;
    let base = level(magnitude / count);
    let mut input = [0; FEATURES];
    input[0] = base - 32;
    for ((value, total), lag) in input[1..].iter_mut().zip(changes).zip(LAGS) {
        *value = level(total / (count - lag as u32)) - base;
    }
    input.map(|value| value.clamp(-32, 32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_bounds_and_relu() {
        let silence = [0; FRAME_BYTES];
        let mut bytes = [0; MODEL_BYTES];
        bytes[..4].copy_from_slice(MAGIC);
        bytes[4..6].copy_from_slice(&256i16.to_le_bytes());
        let output = 4 + HIDDEN_BYTES;
        bytes[output..output + 2].copy_from_slice(&256i16.to_le_bytes());
        bytes[MODEL_BYTES - 2..].copy_from_slice(&(-128i16).to_le_bytes());
        assert!(!Model::parse(&bytes).unwrap().speech(&silence));

        bytes[4..6].copy_from_slice(&(-256i16).to_le_bytes());
        assert!(Model::parse(&bytes).unwrap().speech(&silence));

        assert!(Model::parse(&bytes[..MODEL_BYTES - 1]).is_none());
        bytes[4..6].copy_from_slice(&i16::MIN.to_le_bytes());
        assert!(Model::parse(&bytes).is_none());
    }
}
