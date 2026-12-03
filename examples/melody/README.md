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
track and fixed tempo of 120 BPM. It writes mono PCM16 WAV at 16 kHz beside
the MIDI. To use a different preset, place its name before the input path
on Vela, or after the output path on Linux. For example, on Vela run
`run /sd/bin/vela-render.elf keys /sd/bin/melody-43.mid`.
Play the WAV on Linux with `pw-play` or through the Tab5 speaker.

## Play through the Tab5 speaker

Build the player and copy it to `bin/` on the SD partition.

```sh
./scripts/build-app.sh examples/melody/Cargo.toml vela-play
```

From Vela, play a prepared WAV or generate and play a melody directly.

```text
run /sd/bin/vela-play.elf /sd/bin/melody-42.wav
run /sd/bin/vela-play.elf model 42
```

WAV input must be mono PCM16LE at 16 kHz and at most 4 MiB. The player
preloads the file into PSRAM. Model mode reads the weights, generates
the melody and synthesizes PCM in memory. It does not create a MIDI or WAV
file. Both paths use the same DMA ring and wait for playback to drain.
`cat /sys/audio` reports the number of frames drained by the last stream.

## Synth presets

- `pluck` is the default. Karplus–Strong excites a short delay line with
  noise. The low-pass feedback loop gives it the attack and decay of a
  plucked string. The implementation uses fixed-point interpolation to
  tune the delay. [Faust physical models](https://faustlibraries.grame.fr/libs/physmodels/).
- `keys` layers a sine fundamental with two faster-decaying harmonics for
  a soft electric-key texture. [DaisySP synthesis modules](https://github.com/daisyAudio/DaisySP/tree/master/Source/Synthesis).
- `triangle` selects the original bright triangle oscillator.
- `duet` plays the melody on plucked strings and adds a quiet keys bass
  part. A bass note starts on each active beat and takes its pitch class
  from the melody. The two parts can overlap and share one mono PCM buffer.

All presets apply short fades and MIDI velocity. The generator still
produces a monophonic MIDI. The bass part in `duet` is synthesized during
playback or WAV rendering.

```text
run /sd/bin/vela-play.elf model 42 pluck
run /sd/bin/vela-play.elf model 42 keys
run /sd/bin/vela-play.elf model 42 triangle
run /sd/bin/vela-play.elf model 42 duet
```
