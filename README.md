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
- [docs/speed.md](docs/speed.md): how fast it is, and what makes it so
- [docs/linux.md](docs/linux.md): the stock kernel: what boots, how, and what that
  does and does not test
- [docs/cheri-linux.md](docs/cheri-linux.md): the CHERI kernel: the system call
  ABI, what we changed, and what is untested
- [docs/userland.md](docs/userland.md): bash, vim, git and a compiler in the guest,
  on disks that are read as they are needed
- [docs/users.md](docs/users.md): who you are there: `user`, with `doas` for root, and how to make
  others
- [docs/malloc.md](docs/malloc.md): the guest's `malloc()`: how it works, what it
  promises, and how fast it is
- [docs/debugging.md](docs/debugging.md): gdb in the guest: how to use it, how it shows
  capabilities, and what a debugger may write
- [docs/js-processes.md](docs/js-processes.md): JavaScript processes: how they
  work, what a program can call, and what they cost
- [docs/embedding.md](docs/embedding.md): **jarvis in a project of your own**, in a page or under
  Node: how to import it, run programs in it, open terminals, and offer files and commands
- [docs/packages.md](docs/packages.md): **the guest's programs as Nix packages**, how to put the ones
  that you want on disks, and how to add yours
- [docs/terminal.md](docs/terminal.md): Ghostty in the page, its font, and the
  guest's console
- [docs/static-hosting.md](docs/static-hosting.md): the page from any web server, as plain
  files
- [docs/host-files.md](docs/host-files.md): directories of the host in the guest:
  what works, and what keeps the guest inside them

## Layout

| Path | What |
|---|---|
| `crates/core` | the hart, the v1 board and the Linux loader; no dependencies, no unsafe code |
| `crates/9p` | serves a directory of the host to the guest; Linux only |
| `crates/run` | runs ELF images and Linux natively |
| `crates/wasm` | the wasm build |
| `web/jarvis/` | the library around it, for pages and Node, with types |
| `web/` | the page, its server, Node runners, and tests of all that |
| `examples/` | those below, and the page that links to them all: `nix run .#all` |
| `examples/env` | another project that uses the library and the packages: an environment with tasks |
| `examples/demo` | another: a page that shell commands read and change. `nix run .#demo` |
| `examples/terminals` | another: a page with as many terminals as you like on one machine. `nix run .#terminals` |
| `examples/playground` | another: a page to write C on, which shows the line where a memory bug faults. `nix run .#playground` |
| `crates/cosim` | lockstep comparison with the Sail model |
| `crates/jitcheck` | comparison of compiled code with the interpreter, in wasm |
| `guest/` | bare-metal test programs |
| `linux/` | kernel and BusyBox configs, `/init`, and a self-test to run in the guest |
| `linux/cheri/` | patches, config and tests for the CHERI kernel |
| `linux/js/` | the guest's half of JavaScript processes, of `/page`, and of `exec()` and `openTerminal()`: drivers, `/bin/js`, `/bin/page`, `/bin/pageexec`, examples and tests |
| `linux/checks/` | tests of the programs on the disks, to run in the guest |
| `pkgs/` | those programs, a package each, with our patches |
| `linux/etc/` | the guest's `/etc`, with Gentoo's bashrc |
| `linux/gdb/` | what the kernel does for a debugger, its test, and the example to debug |
| `linux/bench/` | what `scripts/bench.sh` times in the guest |
| `linux/files/` | fixes to the kernel's 9p client, and tests, for directories of the host |
| `nix/guest/` | the functions that make packages for the guest, disks and images |
| `flake.nix`, `nix/` | the shell, and a [Nix package](#nix-packages) for each piece |

## Build and test

Rust 1.82 or later, and Node 22.3 or later for the wasm runners, 22.15 for
`scripts/build-static.mjs`.

With Nix, no rustup needed, this gives a shell with everything below:

```sh
nix develop                       # nix develop .#sail adds what build-sail.sh needs
```

With direnv, `direnv allow` once does the same whenever you are in the
repository. nix-direnv is optional, but it caches the shell.

```sh
rustup target add wasm32-unknown-unknown    # not under Nix
cargo build --release
cargo build --release -p jarvis-wasm --target wasm32-unknown-unknown
cargo test --release

scripts/build-guest.sh            # needs clang and lld
target/release/jarvis-run target/guest/*.elf
target/release/jarvis-run --purecap target/guest/purecap-only/*.elf
node web/run.js target/guest/*.elf

# what the wasm build compiles, against its interpreter
cargo build --release -p jarvis-jitcheck --target wasm32-unknown-unknown
node scripts/check-jit.mjs
```

Linux:

```sh
scripts/build-linux.sh            # OpenSBI, Linux and BusyBox, unpatched
target/release/jarvis-run linux   # Ctrl-] stops it; `exit` powers off
node web/run-linux.js            # the same in wasm
scripts/check-linux.sh            # both, with scripted input, and compares them
```

CHERI Linux (the first build takes about an hour, most of it LLVM):

```sh
scripts/build-cheri.sh
target/release/jarvis-run linux --dir target/cheri      # BusyBox only
nix build -o target/images .#cheri-images               # the disks need Nix: bash, vim, git, clang and others
ln -s ../images/{disks,profile} target/cheri/
scripts/check-linux.sh cheri
scripts/check-sets.sh
scripts/check-gdb.sh
```

The page keeps `/home` in the browser between runs, and in Chromium its "files" menu can
give the guest a folder of yours ([docs/browser-files.md](docs/browser-files.md)). From the
command line, give it a directory on `/mnt` or where you say, and with `:ro` only to read
([docs/host-files.md](docs/host-files.md)):

```sh
target/release/jarvis-run linux --dir target/cheri --mount ~/jarvis-home --mount ~/src:/src:ro
node web/serve.js --mount ~/jarvis-home     # the page
scripts/check-files.sh            # tests that, on scratch directories
scripts/check-files.sh firefox
scripts/check-files.sh home       # what the browser keeps
```

`cargo run --release -p jarvis-run --example trace -- target/cheri
target/cheri/kernel/System.map 100000000` boots it and reports the first fault it
does not expect, with the capability registers and the last jumps.

`cargo run --release -p jarvis-run --example profile -- target/cheri SCRIPT --elf PROGRAM`
types the lines of SCRIPT, and says how many instructions each took and in which functions
they were. PROGRAM is one that still has its symbols.

JavaScript processes, once CHERI Linux and the wasm module are built:

```sh
scripts/build-terminal.sh         # Ghostty and Iosevka, for the page
node web/serve.js                # then open the address it prints
node web/run-js.js               # the same under Node, in the terminal
scripts/check-js.sh               # the tests, under Node
scripts/check-js.sh firefox       # and in Firefox; needs geckodriver
scripts/check-page.sh             # the same for what the page offers its programs
scripts/check-page.sh firefox
node web/check-exec.js            # running programs and terminals from outside; --page in Firefox
tsc -p web/jarvis                 # the library's types, into target/types
scripts/check-terminal.sh         # the page's terminal, in Firefox
node scripts/build-static.mjs     # the page for any web server, in target/static
scripts/check-static.sh           # that, from servers that know nothing of it
```

In the guest, try `hello.js`, or write a file that starts with `#!/bin/js`.

Against the Sail model (the first build takes about ten minutes):

```sh
scripts/build-sail.sh stock       # upstream, unmodified
scripts/build-sail.sh profile     # patched to match the ISA profile
scripts/build-sail.sh purecap     # the same with no integer mode
target/release/jarvis-cosim target/sail/stock.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so random --tests 5000
target/release/jarvis-cosim target/sail/profile.so bursts --tests 5000   # without Sail
target/release/jarvis-cosim target/sail/profile.so elf FILE.elf...
target/release/jarvis-cosim target/sail/stock.so linux FILE.txt   # types FILE
target/release/jarvis-cosim target/sail/profile.so linux FILE.txt target/cheri
scripts/mutants.py target/sail/stock.so --tests 20000
```

A mismatch prints the seed. `--seed N --tests 1 --trace` replays it with Sail's
own instruction trace.

## Nix packages

The flake has each piece as a package, built in the sandbox from sources
pinned by hash. Nothing needs to be built or fetched beforehand, and nothing goes
into `target/`.

```sh
nix build .#cheri-images          # one piece, by name
nix build .#all                   # every piece; result/ has a link to each. Not what `nix run .#all` runs
nix flake check -L                # all the tests
nix build -L .#checks.x86_64-linux.js    # one of them
nix run                           # serves the page, with CHERI Linux: .#jarvis-web
nix run .#demo                    # or a page that shell commands read and change
nix run .#terminals               # or one with many terminals
nix run .#playground              # or one that runs C, and shows where it faults
nix run .#all                     # or all of these and the first, with a page that links to them
nix run .#jarvis-run -- linux --dir "$(nix build .#cheri-images --no-link --print-out-paths)"
```

Each page is on port 8000. For another, `nix run . -- --port 8001`; the `.` is needed
before `--`. For others to see them, `nix run .#all` with nginx in front:
[docs/static-hosting.md](docs/static-hosting.md#all-pages-on-one-server). To keep files, `nix run . -- --mount ~/jarvis-home`, and they are on
`/mnt`.

A flake sees only what git tracks, so `git add` a new file first.

| Package | What | Built from |
|---|---|---|
| `cheri-llvm` | clang, lld and binutils with RVY. **Slow: over an hour on 4 cores** | `linux/cheri/llvm.patch` |
| `cheri-firmware`, `cheri-kernel` | OpenSBI; the purecap kernel with the drivers of `/dev/js` and `/page` | their patches and configs |
| `cheri-sysroot` | purecap musl, headers and builtins, and a `cc` for guest programs | `linux/cheri/{musl,linux}.patch` |
| `cheri-busybox`, `js-stub` | BusyBox; `/bin/js` | `linux/busybox.config`; `linux/js/js.c` |
| `cheri-rootfs` | those, with the tests and examples, as an initramfs | `linux/{cheri,js}/` |
| `cheri-images` | firmware, kernel, initramfs, disks and [profile](docs/speed.md#profiles), for `--dir`. The profile takes two minutes, again after any change to the others or to the hart | `nix/guest/`, `linux/profile.txt`, `jarvis-run` |
| `guest.NAME` | [a program for the guest](docs/packages.md), such as `guest.bash` | `pkgs/NAME/`, `nix/guest/` |
| `guest-llvm` | the same as `guest.llvm`: clang and lld for the guest. **Slow, like `cheri-llvm`** | `pkgs/llvm/`, `linux/cheri/llvm.patch` |
| `guest-llvm-prof`, `guest-llvm-order` | what `llvm.{prof,order}.xz` there are copies of ([docs/speed.md](docs/speed.md#clang-with-a-profile)). The first compiles it once more. Not in `all` | `pkgs/llvm/pgo*`, `cheri-images` |
| `linux-firmware`, `linux-kernel`, `linux-sysroot`, `linux-busybox`, `linux-rootfs`, `linux-images` | the same for the stock kernel, with nixpkgs' clang | |
| `gen-init-cpio` | the kernel's program that makes an initramfs, for both | |
| `jarvis-run`, `jarvis-wasm`, `jarvis-cosim`, `jarvis-jitcheck` | the native runner, the wasm module, the comparison with Sail, that of compiled code | `crates/core` and their own crate; `crates/9p` for the first, `crates/cosim` and `crates/wasm` for the last |
| `jarvis-terminal` | Ghostty and Iosevka, for the page | pinned sources and `scripts/{build-terminal.sh,split-font.py}` |
| `jarvis-js` | the library for other projects, with types, the wasm and the terminal ([docs/embedding.md](docs/embedding.md)) | `web/jarvis/`, `jarvis-wasm`, `jarvis-terminal` |
| `jarvis-web` | the page and its server | `web/`, `jarvis-wasm`, `jarvis-terminal`, `jarvis-run`, `cheri-images` |
| `jarvis-static` | the page as plain files, for any web server | the same, without the server and `jarvis-run` |
| `jarvis-all` | that page and those of `examples/` on one server | `jarvis-static`, `jarvis-js`, `cheri-images`, `examples/` |
| `guest-programs` | the bare-metal programs | `guest/` |
| `sail-stock`, `sail-profile`, `sail-purecap` | the Sail models. Slow: ten minutes each, x86-64 only | `crates/cosim/sail/` |

The checks are `rust` (`cargo test`), `guest`, `jit` (`scripts/check-jit.mjs`), `linux`
and `cheri` (each kernel booted natively and in wasm, by `scripts/check-linux.sh`), `js`
and `js-firefox` (`scripts/check-js.sh`), `page` and `page-firefox`
(`scripts/check-page.sh`), `demo-firefox`, `terminals-firefox` and `playground-firefox`
(`examples/demo`, `examples/terminals`, `examples/playground`), `all-firefox` (all pages behind
nginx, by `web/check-all.js`), `exec` and `exec-firefox` (`web/check-exec.js`), `example` and
`example-firefox` (`examples/env`), `files` and `files-firefox`, `store`, `home-firefox` and
`folder-chromium` (`scripts/check-files.sh`), `terminal-firefox`
(`scripts/check-terminal.sh`), `static-firefox` (`scripts/check-static.sh`), `gdb` and
`gdb-firefox` (`scripts/check-gdb.sh`), and `sail` (5000 random programs in lockstep).

A check that fails ends with the lines that say what did, and one that has passed is not run
again until something that it uses changes. Its transcript is `log` in the result.

### CI

`.github/workflows/ci.yml` builds and checks every commit on `main`, and pushes the results to
a cache, `jarvis.cachix.org`, for which the repository has a secret, `CACHIX_AUTH_TOKEN`. Without
it, or in a pull request from a fork, it only reads from there. The cache is only for CI, so that it
does not build two compilers for every commit: `.github/nix/action.yml` names it, and the flake
does not.

- `cheri-llvm` and `guest-llvm`, which take hours on GitHub's machines, have jobs of their own,
  which end at once if the cache has them. They are pinned there, since what is used least
  goes first when a cache is full, and nothing asks for a compiler while its results are there.
- Only results are pushed, with what they need to run. Sources are not: LLVM's alone would fill
  a small cache in a few versions.
- Only `linux/cheri/llvm.patch`, the commit in `nix/packages/sources.nix` or a new
  `flake.lock` rebuilds `cheri-llvm`. A new lock file rebuilds everything.

The build scripts above do the same work in `target/`, step by step, and are what
to use while changing a kernel. In the Nix shell, they give the same images to the
byte. Sources are pinned in both places. Evaluation fails if they differ, but flags
are not compared: change both.

## The v1 board

| Address | What |
|---|---|
| `0x0200_0000` | CLINT: `msip`, `mtimecmp`, `mtime`; word access only |
| `0x0c00_0000` | PLIC: 31 sources; context 0 is M-mode, 1 is S-mode; word access only |
| `0x1000_0000` | 16550A serial port, PLIC source 10; byte access only |
| `0x1001_0000` | power off, with an exit code; reads as all ones |
| `0x1002_0000` | JavaScript port, PLIC source 11, if the host has one; word access only |
| `0x1003_0000` | up to 8 virtio disks, 4 KiB each, PLIC sources 16 to 23 |
| `0x1004_0000` | up to 8 virtio 9P devices, for directories of the host, PLIC sources 24 to 31 |
| `0x1005_0000` | virtio console, PLIC source 12, in the page and under `web/run-js.js` |
| `0x8000_0000` | RAM, and the reset pc |

`crates/core/src/fdt.rs` writes the device tree. `mtime` runs at 10 MHz, and
moves only when the host moves it.
