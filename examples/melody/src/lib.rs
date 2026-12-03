#![no_std]

pub mod synth;

const REST: u8 = 128;
const START: usize = 129;
const ROWS: usize = START + 1;
const HEADER: usize = 4 + 2 * (ROWS + 1);
const EVENTS: usize = 64;
const MAX_CHOICES: usize = 48;
pub const MAX_MODEL: usize = HEADER + ROWS * MAX_CHOICES * 4;
// Header (22), up to 2 VLQ bytes and 3 message bytes for each note on/off,
// and up to 5 bytes for end of track including trailing rests.
pub const MAX_MIDI: usize = 22 + EVENTS * 10 + 5;

pub struct Model<'a> {
    offsets: &'a [u8],
    entries: &'a [u8],
}

impl<'a> Model<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if !(HEADER..=MAX_MODEL).contains(&bytes.len()) || !bytes.starts_with(b"VMD1") {
            return None;
        }
        let (offsets, entries) = bytes[4..].split_at(HEADER - 4);
        let model = Self { offsets, entries };
        if model.offset(0) != 0 || model.offset(ROWS) != entries.len() {
            return None;
        }
        for row in 0..ROWS {
            let count = model.offset(row + 1).checked_sub(model.offset(row))?;
            if count > MAX_CHOICES * 4 || (row == START && count == 0) {
                return None;
            }
        }
        entries
            .chunks_exact(4)
            .all(|x| x[0] <= REST && (1..=48).contains(&x[1]) && (x[2] | x[3]) != 0)
            .then_some(model)
    }

    fn offset(&self, row: usize) -> usize {
        usize::from(u16::from_le_bytes([
            self.offsets[2 * row],
            self.offsets[2 * row + 1],
        ])) * 4
    }

    fn row(&self, row: usize) -> &[u8] {
        &self.entries[self.offset(row)..self.offset(row + 1)]
    }

    fn sample(&self, previous: usize, rng: &mut u32) -> (u8, u8) {
        let row = self.row(previous);
        let row = if row.is_empty() { self.row(START) } else { row };
        let weight = |x: &[u8]| u32::from(u16::from_le_bytes([x[2], x[3]]));
        let total: u32 = row.chunks_exact(4).map(weight).sum();
        *rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let mut pick = ((u64::from(*rng) * u64::from(total)) >> 32) as u32;
        for entry in row.chunks_exact(4) {
            let size = weight(entry);
            if pick < size {
                return (entry[0], entry[1]);
            }
            pick -= size;
        }
        unreachable!("validated nonempty row and positive weights")
    }

    /// Format 0 MIDI. A quantization unit is eight ticks at 96 ticks per quarter.
    pub fn generate(&self, seed: u32, buffer: &mut [u8; MAX_MIDI]) -> usize {
        let header = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\0";
        buffer[..header.len()].copy_from_slice(header);
        let mut pos = header.len();
        let mut previous = START;
        let mut rng = seed;
        let mut pause = 0;
        for _ in 0..EVENTS {
            let (pitch, duration) = self.sample(previous, &mut rng);
            previous = usize::from(pitch);
            let ticks = 8 * u16::from(duration);
            if pitch == REST {
                pause += ticks;
                continue;
            }
            delta(buffer, &mut pos, pause);
            pause = 0;
            buffer[pos..pos + 3].copy_from_slice(&[0x90, pitch, 80]);
            pos += 3;
            delta(buffer, &mut pos, ticks);
            buffer[pos..pos + 3].copy_from_slice(&[0x80, pitch, 0]);
            pos += 3;
        }
        delta(buffer, &mut pos, pause);
        buffer[pos..pos + 3].copy_from_slice(&[0xff, 0x2f, 0]);
        pos += 3;
        buffer[18..22].copy_from_slice(&((pos - header.len()) as u32).to_be_bytes());
        pos
    }
}

// Durations can add up to 64 * 384 ticks, which may need three VLQ bytes.
// Each rest consumes an event without a MIDI message, leaving room in MAX_MIDI.
fn delta(buffer: &mut [u8], pos: &mut usize, ticks: u16) {
    if ticks >= 1 << 14 {
        buffer[*pos] = ((ticks >> 14) as u8) | 0x80;
        *pos += 1;
    }
    if ticks >= 1 << 7 {
        buffer[*pos] = ((ticks >> 7) as u8 & 0x7f) | 0x80;
        *pos += 1;
    }
    buffer[*pos] = ticks as u8 & 0x7f;
    *pos += 1;
}
