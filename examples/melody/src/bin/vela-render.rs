#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use vela_melody::synth::{Preset, Score};

#[cfg(target_os = "none")]
vela_sdk::entry!(run);

#[cfg(target_os = "none")]
fn run(app: vela_sdk::App) -> vela_sdk::Result<()> {
    use vela_sdk::{Error, TextBuf, io, memory::Memory};
    let argument = app.argument().trim_ascii();
    let mut preset = Preset::default();
    let mut path = argument;
    if let Some(split) = argument.iter().position(|&b| b.is_ascii_whitespace()) {
        if let Some(selected) = Preset::from_name(&argument[..split]) {
            preset = selected;
            path = argument[split..].trim_ascii_start();
        }
    }
    let Some(stem) = path.strip_suffix(b".mid") else {
        io::ewrite(b"usage: run /sd/bin/vela-render.elf [pluck|keys|triangle|duet] /sd/path.mid\n");
        return Err(Error::InvalidArgument);
    };
    if stem.len() + 4 > 80 {
        return Err(Error::InvalidArgument);
    }
    let mut out_path = TextBuf::<80>::new();
    out_path.append(stem);
    out_path.append(b".wav");
    let fs = app.files();
    match fs.metadata(out_path.as_slice()) {
        Err(Error::NotFound) => {}
        Ok(_) => {
            io::ewrite(b"WAV already exists\n");
            return Err(Error::InvalidArgument);
        }
        Err(err) => return Err(err),
    }
    let mut input = fs.open(path)?;
    let mut buffer = [0; vela_melody::MAX_MIDI + 1];
    let mut used = 0;
    while used < buffer.len() {
        let n = input.read(&mut buffer[used..])?;
        if n == 0 {
            break;
        }
        used += n;
    }
    let Some(score) = Score::parse(&buffer[..used]) else {
        io::ewrite(b"expected a Vela Melody format 0 MIDI\n");
        return Err(Error::InvalidArgument);
    };
    let mut audio = Memory::new(score.wav_len())?;
    score
        .render_wav(audio.as_mut_slice(), preset)
        .ok_or(Error::Io)?;
    let mut output = fs.create(out_path.as_slice())?;
    for chunk in audio.as_slice().chunks(64 * 1024) {
        if let Err(error) = output.write(chunk) {
            let _ = fs.remove(out_path.as_slice());
            return Err(error);
        }
    }
    io::write(out_path.as_slice())?;
    io::write(b"\n")
}

#[cfg(not(target_os = "none"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (input, output, preset) = match &args[..] {
        [input, output] => (input, output, Preset::default()),
        [input, output, preset] => (
            input,
            output,
            Preset::from_name(preset.as_bytes()).ok_or("unknown preset")?,
        ),
        _ => {
            return Err(
                "usage: vela-render <input.mid> <output.wav> [pluck|keys|triangle|duet]".into(),
            );
        }
    };
    let score = Score::parse(&std::fs::read(input)?).ok_or("expected a Vela Melody MIDI")?;
    let mut audio = vec![0; score.wav_len()];
    score
        .render_wav(&mut audio, preset)
        .ok_or("invalid WAV buffer")?;
    std::fs::write(output, audio)?;
    Ok(())
}
