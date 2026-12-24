# jarvis

A software RV32Y machine: 32-bit RISC-V with CHERI, for native and wasm. The
plan is to run Linux on it, with some processes written in JavaScript as web
workers. So far there is the ISA profile and the hart. There is no Linux yet.

- [docs/isa-profile.md](docs/isa-profile.md): what the machine implements, and
  what it shares with jf4j
- [docs/sail-check.md](docs/sail-check.md): how the hart was checked against the
  Sail model, and what was not

## Layout

| Path | What |
|---|---|
| `crates/core` | the hart, bus and v0 board; no dependencies, no unsafe code |
| `crates/run` | runs ELF images natively |
| `crates/wasm`, `web/` | the wasm build, a JavaScript wrapper, and a Node runner |
| `crates/cosim` | lockstep comparison with the Sail model |
| `guest/` | bare-metal test programs |

## Build and test

```sh
rustup target add wasm32-unknown-unknown
cargo build --release
cargo build --release -p jarvis-wasm --target wasm32-unknown-unknown
cargo test --release

scripts/build-guest.sh            # needs clang and lld
target/release/jarvis-run target/guest/*.elf
target/release/jarvis-run --purecap target/guest/purecap-only/*.elf
node web/run.mjs target/guest/*.elf
```

Against the Sail model (the first build takes about ten minutes):

```sh
scripts/build-sail.sh stock       # upstream, unmodified
scripts/build-sail.sh profile     # patched to match the ISA profile
scripts/build-sail.sh purecap     # the same with no integer mode
target/release/jarvis-cosim target/sail/stock.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so elf FILE.elf...
scripts/mutants.py target/sail/stock.so --tests 20000
```

A mismatch prints the seed. `--seed N --tests 1 --trace` replays it with Sail's
own instruction trace.

## The v0 board

| Address | What |
|---|---|
| `0x0200_0000` | CLINT: `msip`, `mtimecmp`, `mtime`; word access only |
| `0x1000_0000` | console data; reads give all-ones when there is no input |
| `0x1001_0000` | power off, with an exit code |
| `0x8000_0000` | RAM, and the reset pc |

`mtime` moves only when the host moves it. Both runners tick it in microseconds.
