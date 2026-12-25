# Programs in the guest, and compiling there

The guest boots from a small file tree in memory, with BusyBox. Everything else comes
from read-only disks, whose contents are fetched as they are read:

- **base**: bash, which is then the shell, GNU coreutils, findutils, diffutils, grep,
  sed, gawk, make, patch and less
- **dev**: clang, lld and LLVM's `ar`, `nm`, `objdump` and so on, with the headers and
  static libraries of musl, libc++ and ncurses
- **gdb**: gdb, and a program to try it on ([debugging.md](debugging.md))

All of it is purecap, the compiler included, and so is what the compiler makes.

```sh
cat >hello.c <<'EOF'
#include <stdio.h>
int main() { printf("a pointer has %zu bytes\n", sizeof(char *)); }
EOF
cc -o hello hello.c && ./hello
```

`cc`, `clang`, `c++` and `clang++` need no options: `/usr/bin/clang.cfg` has them. Use
`make` as usual; `CC` is `cc`. There are no shared libraries. To keep your work, do it
in `/home` in the page, which the browser keeps ([browser-files.md](browser-files.md)), or
in a directory of the host ([host-files.md](host-files.md)).

**The dev disk is not in the images yet.** Its compiler is still being built and tried.

## Disks

A disk is an EROFS image, `DIR/disks/NAME.img`, where DIR has the kernel. `jarvis-run
linux`, `web/run-linux.mjs` and `web/run-js.mjs` attach every one that is there, and
`--disk FILE` adds others. `--no-disks` leaves them out: then the shell is BusyBox's.

The page can't read an image a little at a time from a server that knows nothing of
it, so `scripts/split-disks.mjs` cuts the images into pieces of 1 MiB, packed, and
named by their contents. The page fetches a piece when the guest reads from it, and
the next one ahead of time. The browser caches them for good, since a piece never
changes. A visitor who does not compile never fetches the compiler.

`/init` puts each disk on `/run/sets/NAME`, and all of them, one over the other, on
`/usr`. The top layer is in memory, so `/usr` can be written to, until the machine
stops. A program is found in `/usr/bin` first and then in `/bin`, which is BusyBox's.

To make another disk, put what is to be in `/usr` into a directory and run
`mkfs.erofs NAME.img DIRECTORY`. No compression: the kernel is built without it, since
the pieces are packed already. There can be eight.

The device is virtio-blk, read-only, `crates/core/src/disk.rs`. The host answers a
request when it can, and the guest runs on meanwhile.

## Building them

```sh
scripts/build-cheri.sh            # the cross compiler, the kernel and the sysroot
scripts/build-sets.sh             # all steps; or name some: base cxx gdb compiler dev disks
scripts/check-sets.sh             # tests them natively; or: node, firefox
```

With Nix: `guest-base`, `guest-gdb`, `guest-llvm`, `guest-dev`, `cheri-cxx` and `cheri-disks`, all in
`cheri-images`.

The guest's clang is as much work to build as the one that builds it.

## What had to change

- **LLVM** to run purecap: `linux/sets/llvm.patch`. Mostly pointers that were kept in
  integers of another type, such as the arguments of clang's messages, which are
  `uint64_t`. Also one fix that the guest's compiler has and the cross compiler does
  not, so as not to make everybody build that again: the bounds of variable length
  arrays. The cross compiler asks for exact bounds, and where the capability format
  cannot express them, the array has no tag. It starts at 513 bytes. `cc` in the
  sysroot rounds up what goes into `alloca()`, and `musl.patch` does so for musl's own
  arrays. A program cross-compiled with a large variable length array still crashes.
- **Gnulib's `rawmemchr`**, which reads whole words, past the end of the string.
- **gawk's persistent memory** is off. It needs 64-bit pointers.
- **The device tree has an `rng-seed`.** Nothing in the machine is unpredictable, so
  `getrandom()` waited forever, and `sort -R` with it. Runs with `--counted` have a
  fixed seed.

## Not there

- C11 atomics on one or two bytes, `atomic_flag` among them. The compiler makes them of
  `lr.b` and `lr.h`, which are not in the profile, and the program ends with an illegal
  instruction. Use `int` or larger.
- No manual pages, translations or time zones. The clock is in UTC.
- `cc -shared`, and anything that loads code at run time.
