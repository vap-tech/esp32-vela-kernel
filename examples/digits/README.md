# Seven-segment inference on Tab5

This example trains an integer multiclass perceptron to recognize the ten
standard seven-segment digit patterns. Inference computes one dense layer and
returns the class with the highest score. Linux and Vela share the same Rust
inference code. The Vela program runs in userspace through the SDK.

Build the weights and application from the repository root.

```sh
mkdir -p target/apps
python3 examples/digits/train.py target/apps/digits.bin
./scripts/build-app.sh examples/digits/Cargo.toml vela-digits
```

Copy `target/apps/vela-digits.elf` and `target/apps/digits.bin` to `bin/`
on the Tab5 SD partition, then eject. From the Vela shell, run:

```text
vela:/$ run /sd/bin/vela-digits.elf 1110000
7
```

The seven input bits are segments a through g in order, starting at the top
and going clockwise, with the center segment last. The training set covers
clean patterns. Other patterns still receive the highest-scoring class.

Run the same input on Linux with the same weights.

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo run --manifest-path examples/digits/Cargo.toml --locked --target "$host" -- target/apps/digits.bin 1110000
```

The 164-byte model starts with `VDG1`, followed by ten rows of seven weights
and one bias each, stored as little-endian signed 16-bit integers.
