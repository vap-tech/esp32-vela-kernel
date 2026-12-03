#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use vela_vad::{FRAME_BYTES, Model};

// Share frame handling and printed decisions between the host and Tab5.
fn process<E>(
    model: &Model<'_>,
    buffer: &mut [u8],
    mut read: impl FnMut(&mut [u8]) -> Result<usize, E>,
    mut write: impl FnMut(&[u8]) -> Result<(), E>,
    truncated: E,
) -> Result<(), E> {
    let mut line = [b'\n'; 51];
    let mut used = 0;
    loop {
        let len = fill(buffer, &mut read)?;
        let mut frames = buffer[..len].chunks_exact(FRAME_BYTES);
        for frame in &mut frames {
            line[used] = if model.speech(frame.try_into().unwrap()) {
                b'1'
            } else {
                b'0'
            };
            used += 1;
            if used == line.len() - 1 {
                write(&line)?;
                used = 0;
            }
        }
        if len < buffer.len() {
            if !frames.remainder().is_empty() {
                return Err(truncated);
            }
            if used != 0 {
                line[used] = b'\n';
                write(&line[..=used])?;
            }
            return Ok(());
        }
    }
}

fn fill<E>(
    buffer: &mut [u8],
    mut read: impl FnMut(&mut [u8]) -> Result<usize, E>,
) -> Result<usize, E> {
    let mut len = 0;
    while len < buffer.len() {
        let n = read(&mut buffer[len..])?;
        if n == 0 {
            break;
        }
        len += n;
    }
    Ok(len)
}

const BATCH_BYTES: usize = 6 * FRAME_BYTES;

#[cfg(target_os = "none")]
vela_sdk::entry!(run);

#[cfg(target_os = "none")]
fn run(app: vela_sdk::App) -> vela_sdk::Result<()> {
    use vela_sdk::{Error, io, memory::Memory};
    let path = app.argument().trim_ascii();
    if path.is_empty() {
        io::ewrite(b"usage: run /sd/bin/vela-vad.elf /sd/path.pcm\n");
        return Err(Error::InvalidArgument);
    }
    let mut weights = [0; vela_vad::MODEL_BYTES + 1];
    let files = app.files();
    let mut file = files.open(b"/sd/bin/vad.bin")?;
    let len = fill(&mut weights, |out| file.read(out))?;
    let model = Model::parse(&weights[..len]).ok_or(Error::InvalidArgument)?;
    let mut pcm = files.open(path)?;
    let mut memory = Memory::new(BATCH_BYTES)?;
    process(
        &model,
        memory.as_mut_slice(),
        |out| pcm.read(out),
        io::write,
        Error::InvalidArgument,
    )
}

#[cfg(not(target_os = "none"))]
fn main() -> std::io::Result<()> {
    use std::{
        env, fs,
        io::{self, Read, Write},
    };
    let mut args = env::args().skip(1);
    let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
    let option = args
        .next()
        .ok_or_else(|| invalid("expected model path or --features"))?;
    let path = args.next().ok_or_else(|| invalid("expected PCM path"))?;
    let mut out = io::stdout().lock();
    if option == "--features" {
        let data = fs::read(path)?;
        if data.len() % FRAME_BYTES != 0 {
            return Err(invalid("partial PCM frame"));
        }
        for frame in data.chunks_exact(FRAME_BYTES) {
            let features = vela_vad::features(frame.try_into().unwrap());
            for value in features {
                write!(out, "{value} ")?;
            }
            writeln!(out)?;
        }
        return Ok(());
    }
    let weights = fs::read(option)?;
    let model = Model::parse(&weights).ok_or_else(|| invalid("invalid model"))?;
    let mut pcm = fs::File::open(path)?;
    process(
        &model,
        &mut [0; BATCH_BYTES],
        |out| pcm.read(out),
        |line| out.write_all(line),
        invalid("partial PCM frame"),
    )
}
