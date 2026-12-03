#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

fn wav_pcm(mut wav: &[u8]) -> Option<&[u8]> {
    let (header, rest) = wav.split_at_checked(12)?;
    if &header[..4] != b"RIFF"
        || &header[8..] != b"WAVE"
        || u32::from_le_bytes(header[4..8].try_into().ok()?) as usize != wav.len() - 8
    {
        return None;
    }
    wav = rest;
    let mut format = None;
    let mut data = None;
    while !wav.is_empty() {
        let (header, rest) = wav.split_at_checked(8)?;
        let len = u32::from_le_bytes(header[4..8].try_into().ok()?) as usize;
        let (chunk, rest) = rest.split_at_checked(len)?;
        wav = rest.get(len & 1..)?;
        match &header[..4] {
            b"fmt " if format.is_none() => {
                // PCM tag, mono, 16000 Hz, 32000 bytes/s, two bytes per frame, 16 bits.
                format = Some(
                    chunk.starts_with(&[1, 0, 1, 0, 0x80, 0x3e, 0, 0, 0, 0x7d, 0, 0, 2, 0, 16, 0]),
                );
            }
            b"data" if data.is_none() && len > 0 && len.is_multiple_of(2) => data = Some(chunk),
            b"fmt " | b"data" => return None,
            _ => {}
        }
    }
    if format == Some(true) { data } else { None }
}

#[cfg(target_os = "none")]
vela_sdk::entry!(run);

#[cfg(target_os = "none")]
fn load(
    files: vela_sdk::fs::FileSystem,
    path: &[u8],
    limit: usize,
) -> vela_sdk::Result<vela_sdk::memory::Memory> {
    use vela_sdk::{Error, memory::Memory};
    let size = files.metadata(path)?.size as usize;
    if size == 0 || size > limit {
        return Err(Error::InvalidArgument);
    }
    let mut memory = Memory::new(size)?;
    let mut file = files.open(path)?;
    let mut buffer = memory.as_mut_slice();
    while !buffer.is_empty() {
        let n = file.read(buffer)?;
        if n == 0 {
            return Err(Error::Io);
        }
        buffer = &mut buffer[n..];
    }
    Ok(memory)
}

#[cfg(target_os = "none")]
fn run(app: vela_sdk::App) -> vela_sdk::Result<()> {
    use vela_melody::{
        Model,
        synth::{Preset, Score},
    };
    use vela_sdk::{Error, audio, io, memory::Memory};

    let argument = app.argument().trim_ascii();
    if let Some(options) = argument.strip_prefix(b"model ") {
        let options = core::str::from_utf8(options).map_err(|_| Error::InvalidArgument)?;
        let mut words = options.split_ascii_whitespace();
        let seed = words
            .next()
            .and_then(|seed| seed.parse::<u32>().ok())
            .ok_or(Error::InvalidArgument)?;
        let preset = match words.next() {
            Some(name) => Preset::from_name(name.as_bytes()).ok_or(Error::InvalidArgument)?,
            None => Preset::default(),
        };
        if words.next().is_some() {
            return Err(Error::InvalidArgument);
        }
        let model = load(app.files(), b"/sd/bin/melody.bin", vela_melody::MAX_MODEL)?;
        let model = Model::parse(model.as_slice()).ok_or(Error::InvalidArgument)?;
        let mut midi = [0; vela_melody::MAX_MIDI];
        let len = model.generate(seed, &mut midi);
        let score = Score::parse(&midi[..len]).ok_or(Error::InvalidArgument)?;
        let mut pcm = Memory::new(score.pcm_len())?;
        score
            .render_pcm(pcm.as_mut_slice(), preset)
            .ok_or(Error::Io)?;
        io::write(b"Playing melody from model\n")?;
        audio::play_pcm16(pcm.as_slice())?;
    } else {
        if !argument.ends_with(b".wav") {
            io::ewrite(b"usage: run /sd/bin/vela-play.elf /sd/song.wav | model <seed> [pluck|keys|triangle|duet]\n");
            return Err(Error::InvalidArgument);
        }
        // Preload audio into PSRAM so SD latency cannot starve this player.
        let wav = load(app.files(), argument, 4 * 1024 * 1024)?;
        let Some(pcm) = wav_pcm(wav.as_slice()) else {
            io::ewrite(b"expected a mono 16 kHz PCM16 WAV\n");
            return Err(Error::InvalidArgument);
        };
        io::write(b"Playing WAV\n")?;
        audio::play_pcm16(pcm)?;
    }
    io::write(b"Playback complete\n")
}

#[cfg(not(target_os = "none"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("expected WAV path")?;
    let data = std::fs::read(path)?;
    let pcm = wav_pcm(&data).ok_or("expected a mono 16 kHz PCM16 WAV")?;
    println!("{} frames at 16000 Hz", pcm.len() / 2);
    Ok(())
}
