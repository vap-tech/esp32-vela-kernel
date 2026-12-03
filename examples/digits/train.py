#!/usr/bin/env python3
"""Train a multiclass perceptron on standard seven-segment digits."""
import argparse
import struct
from pathlib import Path

PATTERNS = (
    "1111110", "0110000", "1101101", "1111001", "0110011",
    "1011011", "1011111", "1110000", "1111111", "1111011",
)


def train():
    inputs = [[2 * int(bit) - 1 for bit in pattern] + [1] for pattern in PATTERNS]
    weights = [[0] * 8 for _ in PATTERNS]
    for _ in range(100):
        mistakes = 0
        for expected, features in enumerate(inputs):
            scores = [sum(w * x for w, x in zip(row, features)) for row in weights]
            predicted = scores.index(max(scores))
            if predicted == expected:
                continue
            mistakes += 1
            for i, feature in enumerate(features):
                weights[expected][i] += feature
                weights[predicted][i] -= feature
        if mistakes == 0:
            return b"VDG1" + b"".join(struct.pack("<8h", *row) for row in weights)
    raise RuntimeError("training did not converge")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.write_bytes(train())
