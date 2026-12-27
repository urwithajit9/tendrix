# Fuzzing (SEC-010)

| Target | What it attacks | What must hold |
|---|---|---|
| `genome` | Every Genome message that converts to a Seed type, plus telemetry | No panic; what converts survives the trip back |
| `downlink` | Commands and weather from Canopy's broker | Nothing unsigned is accepted; a signed command works once, for its own target |
| `radio` | The Grove radio's serial stream: COBS framing, then each frame | Memory stays bounded; a device publishes only in its own name; a whole frame after any noise arrives intact |

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cargo +nightly fuzz run genome -- -max_total_time=60
```

A crash is saved in `fuzz/artifacts/`. Turn it into an ordinary test beside
the code it broke, then fix the code.

ESP-NOW frames and the valve commands a device reads are fuzzed where that
code lives: `air`, in `tendrix-firmware/fuzz`.
