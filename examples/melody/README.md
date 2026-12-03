# MIDI melody generation on Vela

The host trainer reads a MIDI directory recursively and keeps the longest
monophonic track/channel in each file. It skips percussion, deduplicates
quantized sequences, and keeps roughly 10% of the tunes out of training.
The model learns distributions over the next note or rest and its duration
given the preceding pitch. The Rust sampler writes 64 events to a format 0
MIDI. Timing uses twelfths of a quarter note so both straight and triplet
rhythms fit the grid. The output uses a fixed piano voice and default tempo.

## Build and train

From the repository root, give the trainer a directory of MIDI files you
can use. The example used the melody-only files in the
[Nottingham Dataset](https://github.com/jukedeck/nottingham-dataset/tree/0992bb6cd864f6d4b90d6663e08c0ef53ffaa08f)
at commit `0992bb6`. The upstream repository supplies the corpus and its GPLv3
license. This example does not vendor the corpus or resulting weights.

```sh
mkdir -p target/apps
uv run --no-project --with mido==1.3.3 python examples/melody/train.py \
  /path/to/Nottingham/MIDI/melody target/apps/melody.bin
./scripts/build-app.sh examples/melody/Cargo.toml vela-melody
```

Copy `vela-melody.elf` and `melody.bin` from `target/apps` to `bin/` on
the Tab5 SD partition, then eject. From the Vela shell:

```text
run /sd/bin/vela-melody.elf 42
/sd/bin/melody-42.mid
```

The integer seed makes sampling reproducible. Use a new seed if the output
file already exists. The MIDI is written to SD and can be opened in a
sequencer or MIDI player on the host.

To run the same sampler on Linux:

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo run --manifest-path examples/melody/Cargo.toml --release --locked \
  --target "$host" -- target/apps/melody.bin 42 target/apps/linux-42.mid
```

Holdout coverage measures how often the observed transition is present in
the trained table. Musical quality and novelty require separate evaluation.
The model uses one preceding pitch as context, so it can learn local
patterns and may repeat phrases without establishing a larger structure.

## Render to playable WAV

Build and copy the renderer to the same SD `bin/` directory.

```sh
./scripts/build-app.sh examples/melody/Cargo.toml vela-render
```

Generate and render a melody from the Vela shell.

```text
run /sd/bin/vela-melody.elf 43
run /sd/bin/vela-render.elf /sd/bin/melody-43.mid
```

The renderer accepts the generator's format 0 MIDI with one monophonic
track and fixed tempo of 120 BPM. It synthesizes a triangle wave with short
fades and writes mono PCM16 WAV at 16 kHz beside the MIDI. Export the SD and
play the WAV on Linux with `pw-play` or another WAV player. Tab5 speaker
output requires an I²S and ES8388 driver.
