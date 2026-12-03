//! Renderer for the fixed-tempo, monophonic MIDI emitted by Vela Melody.

mod voice;

#[derive(Clone, Copy, Default)]
pub enum Preset {
    #[default]
    Pluck,
    Keys,
    Triangle,
    Duet,
}

impl Preset {
    pub fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"pluck" => Some(Self::Pluck),
            b"keys" => Some(Self::Keys),
            b"triangle" => Some(Self::Triangle),
            b"duet" => Some(Self::Duet),
            _ => None,
        }
    }
}

const RATE: u32 = 16_000;
const HEADER: usize = 44;
const QUARTER_TICKS: u32 = 96;
const MAX_TICKS: u32 = 64 * 384;
const MAX_NOTES: usize = 64;

#[derive(Clone, Copy, Default)]
struct Note {
    start: u32,
    end: u32,
    pitch: u8,
    velocity: u8,
}

pub struct Score {
    notes: [Note; MAX_NOTES],
    count: usize,
    ticks: u32,
}

impl Score {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if !bytes.starts_with(b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk") {
            return None;
        }
        let length = u32::from_be_bytes(bytes.get(18..22)?.try_into().ok()?) as usize;
        let mut track = bytes.get(22..)?;
        if track.len() != length {
            return None;
        }

        let mut score = Self {
            notes: [Note::default(); MAX_NOTES],
            count: 0,
            ticks: 0,
        };
        let mut active = None;
        loop {
            let time = score.ticks.checked_add(delta(&mut track)?)?;
            if time > MAX_TICKS {
                return None;
            }
            score.ticks = time;
            let [kind, pitch, velocity] = *track.first_chunk::<3>()?;
            track = &track[3..];
            match (kind, pitch, velocity) {
                (0xff, 0x2f, 0) if track.is_empty() && active.is_none() => return Some(score),
                (0x90, 0..=127, 1..=127) if active.is_none() => {
                    active = Some((time, pitch, velocity))
                }
                (0x80, 0..=127, 0..=127) | (0x90, 0..=127, 0) => {
                    let (start, expected, velocity) = active.take()?;
                    if pitch != expected || time <= start {
                        return None;
                    }
                    *score.notes.get_mut(score.count)? = Note {
                        start,
                        end: time,
                        pitch,
                        velocity,
                    };
                    score.count += 1;
                }
                _ => return None,
            }
        }
    }

    pub fn pcm_len(&self) -> usize {
        2 * samples_at(self.ticks)
    }

    pub fn wav_len(&self) -> usize {
        HEADER + self.pcm_len()
    }

    pub fn render_wav(&self, out: &mut [u8], preset: Preset) -> Option<()> {
        if out.len() != self.wav_len() {
            return None;
        }
        let data_len = (out.len() - HEADER) as u32;
        out[..4].copy_from_slice(b"RIFF");
        out[4..8].copy_from_slice(&(data_len + 36).to_le_bytes());
        out[8..16].copy_from_slice(b"WAVEfmt ");
        out[16..20].copy_from_slice(&16u32.to_le_bytes());
        out[20..24].copy_from_slice(&[1, 0, 1, 0]); // PCM, mono.
        out[24..28].copy_from_slice(&RATE.to_le_bytes());
        out[28..32].copy_from_slice(&(RATE * 2).to_le_bytes());
        out[32..36].copy_from_slice(&[2, 0, 16, 0]); // Block size and bit depth.
        out[36..40].copy_from_slice(b"data");
        out[40..44].copy_from_slice(&data_len.to_le_bytes());
        self.render_pcm(&mut out[HEADER..], preset)
    }

    pub fn render_pcm(&self, out: &mut [u8], preset: Preset) -> Option<()> {
        if out.len() != self.pcm_len() {
            return None;
        }
        out.fill(0);

        let duet = matches!(preset, Preset::Duet);
        for note in &self.notes[..self.count] {
            let start = 2 * samples_at(note.start);
            let end = 2 * samples_at(note.end);
            voice::note(
                preset,
                &mut out[start..end],
                phase_step(note.pitch),
                note.start ^ u32::from(note.pitch),
                if duet {
                    note.velocity - note.velocity / 4
                } else {
                    note.velocity
                },
            );
        }
        if duet {
            self.add_bass(out);
        }
        Some(())
    }

    fn add_bass(&self, out: &mut [u8]) {
        let mut notes = self.notes[..self.count].iter().peekable();
        for beat in (0..self.ticks).step_by(QUARTER_TICKS as usize) {
            while notes.peek().is_some_and(|note| note.end <= beat) {
                notes.next();
            }
            let Some(anchor) = notes.peek() else { break };
            let beat_end = (beat + QUARTER_TICKS).min(self.ticks);
            let start = beat.max(anchor.start);
            if start >= beat_end {
                continue;
            }
            let end = (start + QUARTER_TICKS * 3 / 4).min(beat_end);
            // Keep the pitch class from the note sounding at this beat or
            // the first note that enters during it. Fold it into the bass range.
            let pitch = if anchor.pitch >= 48 {
                36 + anchor.pitch % 12
            } else {
                anchor.pitch.saturating_sub(12)
            };
            voice::mix_keys(
                &mut out[2 * samples_at(start)..2 * samples_at(end)],
                phase_step(pitch),
                32,
            );
        }
    }
}

fn delta(track: &mut &[u8]) -> Option<u32> {
    let mut value = 0;
    for _ in 0..4 {
        let (&first, rest) = track.split_first()?;
        *track = rest;
        value = (value << 7) | u32::from(first & 0x7f);
        if first & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn samples_at(ticks: u32) -> usize {
    (ticks * (RATE / 2) / QUARTER_TICKS) as usize // 120 BPM.
}

fn phase_step(pitch: u8) -> u32 {
    // C4..B4 frequencies rounded to millihertz, A4 = 440 Hz.
    const FREQUENCY: [u32; 12] = [
        261626, 277183, 293665, 311127, 329628, 349228, 369994, 391995, 415305, 440000, 466164,
        493883,
    ];
    let octave = i32::from(pitch / 12) - 5;
    let base =
        ((u64::from(FREQUENCY[usize::from(pitch % 12)]) << 32) / u64::from(RATE * 1000)) as u32;
    if octave < 0 {
        base >> octave.unsigned_abs()
    } else {
        base << octave
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pluck_rings_and_decays_at_a4() {
        let mut pcm = [0; 2 * 8000];
        voice::note(Preset::Pluck, &mut pcm, phase_step(69), 69, 80);
        let energy = |bytes: &[u8]| -> i64 {
            bytes
                .chunks_exact(2)
                .map(|p| {
                    let v = i64::from(i16::from_le_bytes([p[0], p[1]]));
                    v * v
                })
                .sum()
        };
        let early = energy(&pcm[200..1200]);
        let late = energy(&pcm[12_000..13_000]);
        assert!(early > 1_000_000);
        assert!(late < early / 2);
        assert_eq!(&pcm[..2], &[0, 0]);
        assert_eq!(&pcm[pcm.len() - 2..], &[0, 0]);
    }

    #[test]
    fn duet_adds_a_separate_bass_after_the_pickup() {
        // First quarter silent, then a short A4. Bass continues beyond the
        // melody note, but the original leading rest stays empty.
        let midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0c\x60\x90\x45\x50\x18\x80\x45\0\x60\xff\x2f\0";
        let score = Score::parse(midi).unwrap();
        let mut duet = [0; 36_000];
        let mut solo = [0; 36_000];
        let len = score.pcm_len();
        score.render_pcm(&mut duet[..len], Preset::Duet).unwrap();
        score.render_pcm(&mut solo[..len], Preset::Pluck).unwrap();
        let start = 2 * samples_at(96);
        assert!(duet[..start].iter().all(|&b| b == 0));
        let lead_end = 2 * samples_at(120);
        let bass_end = 2 * samples_at(168);
        assert!(solo[lead_end..bass_end].iter().all(|&b| b == 0));
        assert!(duet[lead_end..bass_end].iter().any(|&b| b != 0));
    }

    #[test]
    fn renders_note_after_rest_and_rejects_truncation() {
        let midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0c\x18\x90\x45\x50\x18\x80\x45\0\x18\xff\x2f\0";
        let score = Score::parse(midi).unwrap();
        let mut wav = [0; HEADER + 2 * 6000];
        score.render_wav(&mut wav, Preset::Triangle).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert!(wav[HEADER..HEADER + 4000].iter().all(|&b| b == 0));
        assert!(wav[HEADER + 4000..HEADER + 8000].iter().any(|&b| b != 0));
        assert!(wav[HEADER + 8000..].iter().all(|&b| b == 0));
        assert!(Score::parse(&midi[..midi.len() - 1]).is_none());
    }
}
