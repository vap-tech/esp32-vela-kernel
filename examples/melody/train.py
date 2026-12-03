#!/usr/bin/env python3
"""Learn pitch and rhythm transitions from monophonic MIDI tracks."""
import argparse
from collections import Counter
import hashlib
from pathlib import Path
import struct
import sys

import mido

REST, START = 128, 129
ROWS = START + 1
MAX_CHOICES = 48
MAX_DURATION = 48


def tracks(midi):
    for track in midi.tracks:
        channels = {}
        tick = 0
        for msg in track:
            tick += msg.time
            if msg.type in ("note_on", "note_off") and msg.channel != 9:
                channels.setdefault(msg.channel, []).append((tick, msg))
        for events in channels.values():
            notes = []
            active = None
            for tick, msg in events:
                if msg.type == "note_on" and msg.velocity:
                    if active is not None:
                        break  # Overlapping notes, not a monophonic track.
                    active = (tick, msg.note)
                elif active is None or active[1] != msg.note:
                    break
                else:
                    if tick > active[0]:
                        notes.append((active[0], tick, msg.note))
                    active = None
            else:
                if active is None and notes:
                    yield notes


def melody(path):
    midi = mido.MidiFile(path)
    if midi.ticks_per_beat <= 0:
        return ()
    notes = max(tracks(midi), key=len, default=[])
    if len(notes) < 8:
        return ()
    # Relative origin preserves pickups within a melody and drops leading silence.
    origin = notes[0][0]
    end = 0
    tokens = []
    for on, off, pitch in notes:
        start = max(end, round(12 * (on - origin) / midi.ticks_per_beat))
        finish = max(start + 1, round(12 * (off - origin) / midi.ticks_per_beat))
        if start > end:
            tokens.append((REST, min(MAX_DURATION, start - end)))
        tokens.append((pitch, min(MAX_DURATION, finish - start)))
        end = finish
    return tuple(tokens)


def transitions(tune):
    previous = START
    for event in tune:
        yield previous, event
        previous = event[0]


def pack(rows):
    offsets = [0]
    entries = bytearray()
    for row in rows:
        highest = max(row.values(), default=0)
        for (pitch, duration), count in row.most_common(MAX_CHOICES):
            weight = max(1, count * min(highest, 65535) // highest)
            entries += struct.pack("<BBH", pitch, duration, weight)
        offsets.append(len(entries) // 4)
    return b"VMD1" + struct.pack(f"<{len(offsets)}H", *offsets) + entries


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("corpus", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    source = sorted(p for p in args.corpus.rglob("*") if p.is_file() and p.suffix.lower() in (".mid", ".midi"))
    rows = [Counter() for _ in range(ROWS)]
    seen = set()
    held_out = []
    trained = 0
    for path in source:
        try:
            tune = melody(path)
        except (OSError, EOFError, ValueError, IndexError) as error:
            print(f"Skipping {path}: {error}", file=sys.stderr)
            continue
        if not tune:
            continue
        digest = hashlib.sha256(bytes(v for event in tune for v in event)).digest()
        if digest in seen:
            continue
        seen.add(digest)
        if digest[0] < 26:
            held_out.append(tune)
        else:
            trained += 1
            for previous, event in transitions(tune):
                rows[previous][event] += 1
    if not trained:
        parser.error("no unique training melodies with at least eight notes")
    model = pack(rows)
    args.output.write_bytes(model)
    kept = [dict(row.most_common(MAX_CHOICES)) for row in rows]
    checks = [event in kept[previous] for tune in held_out for previous, event in transitions(tune)]
    print(f"{len(source)} MIDI files, {trained} training tunes, {len(held_out)} held out")
    print(f"Transition coverage on holdout: {sum(checks)}/{len(checks)}, model: {len(model)} bytes")


if __name__ == "__main__":
    main()
