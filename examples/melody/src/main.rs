#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use vela_melody::{MAX_MIDI, Model};

#[cfg(target_os = "none")]
vela_sdk::entry!(run);

#[cfg(target_os = "none")]
fn run(app: vela_sdk::App) -> vela_sdk::Result<()> {
    use vela_sdk::{Error, TextBuf, io, memory::Memory};
    let Ok(seed) = core::str::from_utf8(app.argument().trim_ascii())
        .unwrap_or_default()
        .parse::<u32>()
    else {
        io::ewrite(b"usage: run /sd/bin/vela-melody.elf <integer seed>\n");
        return Err(Error::InvalidArgument);
    };
    let files = app.files();
    let mut path = TextBuf::<48>::new();
    path.append(b"/sd/bin/melody-");
    path.decimal(seed);
    path.append(b".mid");
    match files.metadata(path.as_slice()) {
        Err(Error::NotFound) => {}
        Ok(_) => {
            io::ewrite(b"output already exists, choose another seed\n");
            return Err(Error::InvalidArgument);
        }
        Err(err) => return Err(err),
    }
    let model_path = b"/sd/bin/melody.bin";
    let size = files.metadata(model_path)?.size as usize;
    if size == 0 || size > vela_melody::MAX_MODEL {
        return Err(Error::InvalidArgument);
    }
    let mut memory = Memory::new(size + 1)?;
    let mut data = files.open(model_path)?;
    let buffer = memory.as_mut_slice();
    let mut used = 0;
    while used < buffer.len() {
        let count = data.read(&mut buffer[used..])?;
        if count == 0 {
            break;
        }
        used += count;
    }
    if used != size {
        return Err(Error::Io);
    }
    let model = Model::parse(&buffer[..used]).ok_or(Error::InvalidArgument)?;
    let mut midi = [0; MAX_MIDI];
    let len = model.generate(seed, &mut midi);
    let mut output = files.create(path.as_slice())?;
    if let Err(error) = output.write(&midi[..len]) {
        let _ = files.remove(path.as_slice());
        return Err(error);
    }
    io::write(path.as_slice())?;
    io::write(b"\n")
}

#[cfg(not(target_os = "none"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [model, seed, output] = &args[..] else {
        return Err("usage: vela-melody <model> <seed> <output.mid>".into());
    };
    let bytes = std::fs::read(model)?;
    let model = Model::parse(&bytes).ok_or("invalid VMD1 model")?;
    let mut midi = [0; MAX_MIDI];
    let len = model.generate(seed.parse()?, &mut midi);
    std::fs::write(output, &midi[..len])?;
    Ok(())
}
