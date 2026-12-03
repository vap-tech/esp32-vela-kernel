#!/usr/bin/env python3
"""Train the VAD1 smoke-test model from an isolated speech recording."""
import argparse
import math
from pathlib import Path
import random
import struct
import subprocess
import tempfile

SAMPLES = 320
FRAME_BYTES = 2 * SAMPLES
HIDDEN = 12


def samples(frame):
    return struct.unpack("<320h", frame)


def noise(rng, index):
    # Alternate silence, white noise, low-pass noise and stationary tones.
    kind = index % 4
    gain = rng.uniform(10, 2500)
    phase = rng.uniform(0, math.tau)
    step = math.tau * rng.uniform(70, 2600) / 16000
    low = 0.0
    values = []
    for i in range(SAMPLES):
        white = rng.uniform(-1, 1)
        low = 0.92 * low + 0.08 * white
        values.append(round(gain * (0, white, 3 * low, math.sin(phase + step * i))[kind]))
    return struct.pack("<320h", *values)


def train(rows, labels, rng):
    hidden = [[rng.uniform(-0.2, 0.2) for _ in range(9)] for _ in range(HIDDEN)]
    output = [rng.uniform(-0.2, 0.2) for _ in range(HIDDEN + 1)]
    order = list(range(len(labels)))
    for _ in range(40):
        rng.shuffle(order)
        for i in order:
            x = [v / 32 for v in rows[i]] + [1]
            h = [max(0, sum(w * v for w, v in zip(row, x))) for row in hidden] + [1]
            score = sum(w * v for w, v in zip(output, h))
            p = 1 / (1 + math.exp(-max(-40, min(40, score))))
            step = 0.025 * (p - labels[i])
            for j, row in enumerate(hidden):
                if h[j] > 0:
                    for k, v in enumerate(x):
                        row[k] -= step * output[j] * v
            for j, v in enumerate(h):
                output[j] -= step * v
    weights = [round(256 * w) for row in [*hidden, output] for w in row]
    if any(abs(w) > 4096 for w in weights):
        raise ValueError("weights exceed the VAD1 range")
    return b"VAD1" + struct.pack(f"<{len(weights)}h", *weights)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runner", type=Path, help="host vela-vad executable")
    parser.add_argument("speech", type=Path, help="isolated speech in mono 16 kHz PCM16LE")
    parser.add_argument("output", type=Path, help="output directory for model and demo clip")
    args = parser.parse_args()
    speech = args.speech.read_bytes()
    split = len(speech) // 2 // FRAME_BYTES * FRAME_BYTES
    rng = random.Random(42)
    frames = []
    labels = []
    for i in range(0, split, FRAME_BYTES):
        frame = speech[i:i + FRAME_BYTES]
        signal = samples(frame)
        # Weak labels from a speech-only clip. Ignore pauses during training.
        if sum(abs(v) for v in signal) // SAMPLES < 120:
            continue
        for gain in (0.25, 0.65, 1):
            values = [round(gain * v) for v in signal]
            frames.extend((struct.pack("<320h", *values), noise(rng, len(labels) // 2)))
            labels.extend((1, 0))
    if not labels or len(speech) - split < FRAME_BYTES:
        parser.error("need an input clip with speech and at least two complete frames")
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory) / "train.pcm"
        path.write_bytes(b"".join(frames))
        result = subprocess.check_output([args.runner.resolve(), "--features", path], text=True)
    model = train([[int(v) for v in line.split()] for line in result.splitlines()], labels, rng)
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "vad.bin").write_bytes(model)
    # Use only the second half of the source for the demo. This is a pipeline
    # fixture with inserted silence, not a held-out-speaker benchmark.
    tail = speech[split:len(speech) // FRAME_BYTES * FRAME_BYTES]
    demo = [b"\0" * (25 * FRAME_BYTES), tail, b"\0" * (25 * FRAME_BYTES)]
    (args.output / "vad-demo.pcm").write_bytes(b"".join(demo))
    print(f"Trained on {len(labels)} frames. Model size {len(model)} bytes.")


if __name__ == "__main__":
    main()
