# Booting stock Linux

An unpatched rv32 kernel boots to a shell on jarvis in integer mode, natively and
in wasm. The point is to find paging, trap and device bugs before any CHERI
kernel work starts.

| Part | Version | Notes |
|---|---|---|
| Firmware | OpenSBI 1.7, `fw_dynamic`, generic platform | runs in M-mode; finds no PMP and copes |
| Kernel | Linux 6.17.0 | `linux/jarvis.config` on top of `allnoconfig`; one hart, no FPU |
| Userland | BusyBox 1.37.0 and `linux/selftest.c`, static, on musl 1.2.5 | rv32imac, soft float, in an initramfs |

Nothing in any of the four source trees is patched. `scripts/build-linux.sh` pins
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
