# Fuzzing (SEC-010)

| Target | What it attacks | What must hold |
|---|---|---|
| `genome` | Every Genome message that converts to a Seed type, plus telemetry | No panic; what converts survives the trip back |
| `downlink` | Commands and weather from Canopy's broker | Nothing unsigned is accepted; a signed command works once, for its own target |

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cargo +nightly fuzz run genome -- -max_total_time=60
```

A crash is saved in `fuzz/artifacts/`. Turn it into an ordinary test beside
the code it broke, then fix the code.

Not covered yet: ESP-NOW frames (`fw-common` in `tendrix-firmware`) and COBS,
which arrives with the radio driver (P2-T10).
