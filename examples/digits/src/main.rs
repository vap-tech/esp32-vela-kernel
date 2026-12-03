#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

const INPUTS: usize = 7;
const CLASSES: usize = 10;
const ROW_BYTES: usize = 2 * (INPUTS + 1);
const MAGIC: &[u8; 4] = b"VDG1";
const MODEL_BYTES: usize = MAGIC.len() + CLASSES * ROW_BYTES;

fn segments(text: &[u8]) -> Option<[i32; INPUTS]> {
    let mut input = [0; INPUTS];
    if text.len() != input.len() {
        return None;
    }
    for (value, &byte) in input.iter_mut().zip(text) {
        *value = match byte {
            b'0' => -1,
            b'1' => 1,
            _ => return None,
        };
    }
    Some(input)
}

// One dense layer with signed 16-bit weights and a bias per class.
// i32 accumulation covers every possible weight/input combination.
fn predict(model: &[u8], input: [i32; INPUTS]) -> Option<u8> {
    if model.len() != MODEL_BYTES || !model.starts_with(MAGIC) {
        return None;
    }
    let mut best = (i32::MIN, 0);
    for (class, row) in model[MAGIC.len()..].chunks_exact(ROW_BYTES).enumerate() {
        let weights = row
            .chunks_exact(2)
            .map(|b| i32::from(i16::from_le_bytes([b[0], b[1]])));
        let score = weights
            .zip(input.into_iter().chain([1]))
            .map(|(w, x)| w * x)
            .sum();
        if score > best.0 {
            best = (score, class as u8);
        }
    }
    Some(best.1)
}

#[cfg(target_os = "none")]
vela_sdk::entry!(run);

#[cfg(target_os = "none")]
fn run(app: vela_sdk::App) -> vela_sdk::Result<()> {
    use vela_sdk::{Error, io};
    let Some(input) = segments(app.argument()) else {
        io::ewrite(b"usage: run /sd/bin/vela-digits.elf <seven a-g bits>\n");
        return Err(Error::InvalidArgument);
    };
    let mut model = [0; MODEL_BYTES + 1];
    let mut file = app.files().open(b"/sd/bin/digits.bin")?;
    let mut len = 0;
    while len < model.len() {
        let read = file.read(&mut model[len..])?;
        if read == 0 {
            break;
        }
        len += read;
    }
    let Some(digit) = predict(&model[..len], input) else {
        io::ewrite(b"invalid digits model file\n");
        return Err(Error::InvalidArgument);
    };
    io::write(&[b'0' + digit, b'\n'])
}

#[cfg(not(target_os = "none"))]
fn main() -> Result<(), &'static str> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("expected model path")?;
    let text = args.next().ok_or("expected seven a-g bits")?;
    let input = segments(text.as_bytes()).ok_or("invalid seven-segment input")?;
    let model = std::fs::read(path).map_err(|_| "cannot read model")?;
    println!("{}", predict(&model, input).ok_or("invalid model")?);
    Ok(())
}
