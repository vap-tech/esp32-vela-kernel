# Neural VAD on Vela

The userspace ELF reads mono signed 16-bit little-endian PCM at 16 kHz.
Each 20-ms frame produces one digit. `1` means speech and `0` means no
speech. Output wraps after 50 frames, or one second of audio.

The Rust engine computes eight integer audio features and runs an 8 → 12 → 1
MLP with ReLU. Linux and Tab5 use the same frontend and inference code.
The application reads audio in 3,840-byte batches into PSRAM. Vela rounds
the backing allocation to 64 KiB.

## Build and train

From the repository root, supply an isolated speech recording as raw PCM.
For the smoke test the speech came from the
[Whisper test clip](https://github.com/openai/whisper/blob/main/tests/jfk.flac),
converted using `ffmpeg -i speech.flac -ac 1 -ar 16000 -f s16le speech.pcm`.

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo build --manifest-path examples/vad/Cargo.toml --release --locked \
  --target "$host" --target-dir target/vad/host
./scripts/build-app.sh examples/vad/Cargo.toml vela-vad
runner="target/vad/host/$host/release/vela-vad"
python3 examples/vad/train.py "$runner" speech.pcm target/apps
"$runner" target/apps/vad.bin target/apps/vad-demo.pcm
```

Copy `vela-vad.elf`, `vad.bin`, and `vad-demo.pcm` from `target/apps` to
`bin/` on the Tab5 SD partition, then eject. Run from the Vela shell.

```text
run /sd/bin/vela-vad.elf /sd/bin/vad-demo.pcm
```

The trainer uses weak speech labels from the first half of the recording and
generates silence, noise and tones as negatives. The demo clip uses the second
half of the same recording with silence at both ends. This fixture checks the
pipeline. Measuring VAD quality requires independently labeled recordings
with different speakers and real background noise.

## Weights

The 246-byte file begins with ASCII `VAD1` and stores the hidden and output
layers row by row. Each row lists signed little-endian i16 weights followed
by one bias. They use Q8 with magnitude at most 4096. Input features and
hidden activations are scaled by 32. The output logit's sign determines the
decision. The format has one fixed topology.
