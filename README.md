# jarvis

A software RV32Y machine: 32-bit RISC-V with CHERI, for native and wasm. The
plan is to run Linux on it, with some processes written in JavaScript as web
workers. So far there is the ISA profile, the hart, and a stock rv32 Linux 6.17
that boots to a shell on it in integer mode, natively and in wasm. There is no
CHERI kernel and there are no JavaScript processes yet.

- [docs/isa-profile.md](docs/isa-profile.md): what the machine implements, and
  what it shares with jf4j
- [docs/sail-check.md](docs/sail-check.md): how the hart was checked against the
  Sail model, and what was not
- [docs/linux.md](docs/linux.md): what boots, how, and what that does and does
  not test

## Layout

| Path | What |
|---|---|
| `crates/core` | the hart, the v1 board and the Linux loader; no dependencies, no unsafe code |
| `crates/run` | runs ELF images and Linux natively |
| `crates/wasm`, `web/` | the wasm build, a JavaScript wrapper, and Node runners |
| `crates/cosim` | lockstep comparison with the Sail model |
| `guest/` | bare-metal test programs |
| `linux/` | kernel and BusyBox configs, `/init`, and a self-test to run in the guest |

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

Linux:

```sh
scripts/build-linux.sh            # OpenSBI, Linux and BusyBox, unpatched
target/release/jarvis-run linux   # Ctrl-] stops it; `exit` powers off
node web/run-linux.mjs            # the same in wasm
scripts/check-linux.sh            # both, with scripted input, and compares them
```

Against the Sail model (the first build takes about ten minutes):

```sh
scripts/build-sail.sh stock       # upstream, unmodified
scripts/build-sail.sh profile     # patched to match the ISA profile
scripts/build-sail.sh purecap     # the same with no integer mode
target/release/jarvis-cosim target/sail/stock.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so elf FILE.elf...
target/release/jarvis-cosim target/sail/stock.so linux FILE.txt   # types FILE
scripts/mutants.py target/sail/stock.so --tests 20000
```

A mismatch prints the seed. `--seed N --tests 1 --trace` replays it with Sail's
own instruction trace.

## The v1 board

| Address | What |
|---|---|
| `0x0200_0000` | CLINT: `msip`, `mtimecmp`, `mtime`; word access only |
| `0x0c00_0000` | PLIC: 31 sources; context 0 is M-mode, 1 is S-mode; word access only |
| `0x1000_0000` | 16550A serial port, PLIC source 10; byte access only |
| `0x1001_0000` | power off, with an exit code; reads as all ones |
| `0x8000_0000` | RAM, and the reset pc |

`crates/core/src/fdt.rs` writes the device tree. `mtime` runs at 10 MHz, and
moves only when the host moves it.
