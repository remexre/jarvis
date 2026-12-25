# jarvis

A software RV32Y machine: 32-bit RISC-V with CHERI, for native and wasm. The
plan is to run Linux on it, with some processes written in JavaScript as web
workers. There is the ISA profile, the hart, and two kernels that boot to a shell
on it, natively and in wasm: a stock rv32 Linux 6.17 in integer mode, and a
pure-capability Linux 7.1 with a pure-capability userland. On the second, in a
browser or under Node, JavaScript programs run as processes.

- [docs/isa-profile.md](docs/isa-profile.md): what the machine implements, and
  what it shares with jf4j
- [docs/sail-check.md](docs/sail-check.md): how the hart was checked against the
  Sail model, and what was not
- [docs/linux.md](docs/linux.md): the stock kernel: what boots, how, and what that
  does and does not test
- [docs/cheri-linux.md](docs/cheri-linux.md): the CHERI kernel: the system call
  ABI, what we changed, and what is untested
- [docs/js-processes.md](docs/js-processes.md): JavaScript processes: how they
  work, what a program can call, and what they cost

## Layout

| Path | What |
|---|---|
| `crates/core` | the hart, the v1 board and the Linux loader; no dependencies, no unsafe code |
| `crates/run` | runs ELF images and Linux natively |
| `crates/wasm`, `web/` | the wasm build, a JavaScript wrapper, the page, the workers of JavaScript processes, and Node runners |
| `crates/cosim` | lockstep comparison with the Sail model |
| `guest/` | bare-metal test programs |
| `linux/` | kernel and BusyBox configs, `/init`, and a self-test to run in the guest |
| `linux/cheri/` | patches, config and tests for the CHERI kernel |
| `linux/js/` | the guest's half of JavaScript processes: a driver, `/bin/js`, examples and tests |

## Build and test

Rust 1.82 or later, and Node 18 or later for the wasm runners.

With Nix, no rustup needed, either of these gives a shell with everything below:

```sh
nix develop path:./nix            # path:./nix#sail adds what build-sail.sh needs
nix-shell                         # or nix-shell --arg sail true
```

With direnv, `direnv allow` once does the same whenever you are in the
repository. nix-direnv is optional, but it caches the shell.

`path:` is because this repository uses SHA-256 object names, and flakes in Nix
2.36 and Lix 2.95 cannot open such a checkout. It copies the directory it names
to the store, so the flake is in one of its own, away from `target/`.

```sh
rustup target add wasm32-unknown-unknown    # not under Nix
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

CHERI Linux (the first build takes about an hour, most of it LLVM):

```sh
scripts/build-cheri.sh
target/release/jarvis-run linux --dir target/cheri
scripts/check-linux.sh cheri
```

`cargo run --release -p jarvis-run --example trace -- target/cheri
target/cheri/kernel/System.map 100000000` boots it and reports the first fault it
does not expect, with the capability registers and the last jumps.

JavaScript processes, once CHERI Linux and the wasm module are built:

```sh
node web/serve.mjs                # then open the address it prints
node web/run-js.mjs               # the same under Node, in the terminal
scripts/check-js.sh               # the tests, under Node
scripts/check-js.sh firefox       # and in Firefox; needs geckodriver
```

In the guest, try `hello.js`, or write a file that starts with `#!/bin/js`.

Against the Sail model (the first build takes about ten minutes):

```sh
scripts/build-sail.sh stock       # upstream, unmodified
scripts/build-sail.sh profile     # patched to match the ISA profile
scripts/build-sail.sh purecap     # the same with no integer mode
target/release/jarvis-cosim target/sail/stock.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so elf FILE.elf...
target/release/jarvis-cosim target/sail/stock.so linux FILE.txt   # types FILE
target/release/jarvis-cosim target/sail/profile.so linux FILE.txt target/cheri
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
| `0x1002_0000` | JavaScript port, PLIC source 11, if the host has one; word access only |
| `0x8000_0000` | RAM, and the reset pc |

`crates/core/src/fdt.rs` writes the device tree. `mtime` runs at 10 MHz, and
moves only when the host moves it.
