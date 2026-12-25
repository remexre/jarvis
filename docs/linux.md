# Booting stock Linux

An unpatched rv32 kernel boots to a shell on jarvis in integer mode, natively and
in wasm. The point is to find paging, trap and device bugs before any CHERI
kernel work starts.

| Part | Version | Notes |
|---|---|---|
| Firmware | OpenSBI 1.7, `fw_dynamic`, generic platform | runs in M-mode; finds no PMP and copes |
| Kernel | Linux 6.17.0 | `linux/jarvis.config` on top of `allnoconfig`; one hart, no FPU |
| Userland | BusyBox 1.37.0 and `linux/selftest.c`, static, on musl 1.2.5 | rv32imac, soft float, in an initramfs |

Nothing in any of the four source trees is patched. BusyBox is built with
`-DBB_GLOBAL_CONST=`, its own switch for compilers that trip over a pointer it
declares const and then stores to. Without it, clang's `awk` crashes, on QEMU too. `scripts/build-linux.sh` pins
their tarballs by hash. They come from the Ubuntu archive, which carries
upstream's own; kernel.org was out of reach when this was written, so they have
not been compared with it. 6.17 was the nearest release there to 6.16, which the
CHERI Linux port is based on.

## How it starts

`crates/core/src/boot.rs` puts the firmware at the start of RAM, the kernel 4 MiB
in, and the initramfs and device tree at the end. It passes OpenSBI the hart id,
the tree and a `fw_dynamic_info`, as QEMU does. OpenSBI turns on Sstc, delegates
traps, and enters the kernel in S-mode. After that the kernel drives the timer
itself through `stimecmp`, and calls the firmware only for early console output
and power-off.

`menvcfg.Y` stays 0, so CHERI is off for the kernel and everything under it.

## Two clocks

By default the guest's clock is the host's. With `--counted`, it moves by 100 ns
every 8 steps, as if the hart ran at 80 million a second, and skips ahead when
the hart is idle. A run then depends on nothing but its input, so native and wasm
can be compared exactly, and a failure can be replayed.

## Results, 2026-12-25

Steps are instructions, traps and interrupts together. Times are from one shared
4-core cloud machine, so take them as rough.

| Run | Native | wasm under Node 22 |
|---|---|---|
| Boot to a shell and power off, `--counted` | 36,263,744 steps, 0.7 s | the same steps, 1.2 s |
| `linux/check.txt`, `--counted` | 1,077,132,020 steps, 20 s | the same steps, 28 s |
| Speed over the second | 55 million steps/s | 38 million steps/s |
| Typing at it on a terminal, host clock | works, with ^C, tab and line editing | works |

For `linux/check.txt`, native and wasm print the same bytes and end with the same
RAM hash. It runs `linux/selftest.c`, whose 27 checks all pass: faults and the
addresses they report, copy on write, more pages than the TLB holds, generated
code, misaligned words across pages, threads, timer signals, soft float, fork and
exec. On QEMU 8.2 the same firmware, kernel and userland also boot and the same
checks pass.

The kernel's own `rv32_defconfig` (SMP, floating point, networking and drivers
built in) boots on the native build too, with 256 MiB of RAM, and passes the
self-test. It takes about 1.5 billion steps to reach a shell, most of them setting
up trace events. `scripts/build-linux.sh` does not build it.

Against stock Sail, comparing all registers and CSRs after every step and all of
RAM and tags at the end of each window (`scripts/lockstep-linux.sh`):

| Part | Result |
|---|---|
| Boot, to the shell prompt | all 34,484,727 steps agree: 5.3 million in M, 28.1 in S, 1.1 in U |
| Self-test | a sample of 21,500,000 steps agree, a fifth of it, spread evenly |

The device tree has gained `y` and `zyhybrid` since. This kernel ignores them; the
first table was measured again, and the lockstep runs were not.

In these runs `mtime` moves once a step, so the kernel sees more timer
interrupts per instruction than it would otherwise.

## What it turned up

No bug in the hart. Three things around it:

1. OpenSBI refused a power-off region of 4 bytes. The device tree now gives it a
   page.
2. OpenSBI reads the power-off port before writing it, which faulted. It can
   now be read. It gives all ones, because Linux's own power-off driver skips a
   write that would change nothing.
3. The hart had no way to take an external interrupt, since nothing raised one.
   The PLIC now does. Reading a device can also change its interrupt line, so the
   hart looks again after device loads, and not only after stores.

The self-test's first run and an `awk` crash also looked like hart bugs. QEMU did
the same in both cases: one was a wrong constant in the test, the other the
BusyBox problem above.

## What this does not test

- **Devices against a reference.** Sail has none here: 15,273 device accesses ran
  on jarvis alone in the lockstep runs. Linux drives them, and QEMU's versions
  behave alike as far as the self-test can see.
- **The CHERI side.** The kernel runs in integer mode with CHERI off.
- **More than one hart**, floating point, disks and networks. There are none.
- **Memory pressure**, swapping, or long uptimes.
- **The wasm build against Sail.** It is compared with the native one instead.
- **Browsers other than Firefox 162** on Linux, where it boots to a shell. The
  comparisons above are under Node.
