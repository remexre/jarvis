# Programs in the guest, and compiling there

The guest boots from a small file tree in memory, with BusyBox. Everything else comes
from read-only disks, whose contents are fetched as they are read:

- **base**: bash, which is then the shell, GNU coreutils, findutils, diffutils, grep,
  sed, gawk, make, patch and less
- **tools**: vim, tmux and git
- **dev**: clang, lld and LLVM's `ar`, `nm`, `objdump` and so on, with the headers and
  static libraries of musl, libc++ and ncurses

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

Vim is the full kind ("huge"), with its help, syntax files and English spelling, and `vi`
is vim. Nothing is configured, so git asks who you are before the first commit: `git config
--global user.name` and `user.email`. That goes to `~/.gitconfig`, so in the page it is
kept, as `/home` is.

**The dev disk is not in the images yet.** Its compiler is still being built and tried.

## Disks

A disk is an EROFS image, `DIR/disks/NAME.img`, where DIR has the kernel. `jarvis-run
linux`, `web/run-linux.mjs` and `web/run-js.mjs` attach every one that is there, and
`--disk FILE` adds others. `--no-disks` leaves them out: then the shell is BusyBox's.

The page can't read an image a little at a time from a server that knows nothing of
it, so `scripts/split-disks.mjs` cuts the images into pieces of 1 MiB, packed, and
named by their contents. The page fetches a piece when the guest reads from it, and
the next one ahead of time. The browser caches them for good, since a piece never
changes. A visitor who does not compile never fetches the compiler, and one who starts none
of the tools fetches 0.5 MB of them, the table of files.

`/init` puts each disk on `/run/sets/NAME`, and all of them, one over the other, on
`/usr`. The top layer is in memory, so `/usr` can be written to, until the machine
stops. A program is found in `/usr/bin` first and then in `/bin`, which is BusyBox's.

To make another disk, put what is to be in `/usr` into a directory and run
`mkfs.erofs NAME.img DIRECTORY`. No compression: the kernel is built without it, since
the pieces are packed already. There can be eight.

The device is virtio-blk, read-only, `crates/core/src/disk.rs`. The host answers a
request when it can, and the guest runs on meanwhile.

The tools are 40 MB, or 14 MB packed. What the page fetches when they are first used, with
some of what they need from `base`, and how long the guest takes, once it has that:

| | Fetched | Native | Firefox 162 |
|---|---|---|---|
| `vim FILE`, with the defaults and syntax colors, to the first screen | 5.0 MB | 1.2 s | 1.8 s |
| `tmux`, the first one, which starts the server | 1.4 MB | 0.6 s | 1.2 s |
| `git`, then `git add` of 200 new files, on `/tmp` and `/home` | 2.4 MB | 0.8 s | 2.9 s |
| the same in a directory of the host | | 2.0 s | 6.9 s |
| `git commit` of them | | 0.1 s | 0.5 s |
| the same in a directory of the host | | 0.6 s | 2.1 s |

## Building them

```sh
scripts/build-cheri.sh            # the cross compiler, the kernel and the sysroot
scripts/build-sets.sh             # all steps; or name some: base tools cxx compiler dev disks
scripts/check-sets.sh             # tests them natively; or: node, firefox
```

With Nix: `guest-base`, `guest-tools`, `guest-llvm`, `guest-dev`, `cheri-cxx` and `cheri-disks`, all in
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
- **Gnulib's `rawmemchr` and `memchr`**, which read whole words, past the end of the string.
  The second crashed `grep` for some patterns such as `left +│`. musl's own look at the
  bounds.
- **bash** kept saved variables, pointers and `jmp_buf`s among them, at an address where no
  capability can be stored. An error after an `eval` crashed it (`linux/sets/bash.patch`).
- **Vim's older regular expression engine** keeps records of several kinds on one stack. One
  of them had a size that is no multiple of 8, which put the pointers of the next where no
  capability can be stored.
- **Vim and tmux** are patched to start faster too, in `linux/sets/vim.patch` and
  `tmux.patch`. Vim allocated and freed two large lists for each match of a pattern, which
  with musl is four system calls. tmux wrote out all its key bindings for a log that is off.
- **The console is open for reading and writing** as every program's standard input, since
  tmux writes to it.
- **gawk's persistent memory** is off. It needs 64-bit pointers.
- **The device tree has an `rng-seed`.** Nothing in the machine is unpredictable, so
  `getrandom()` waited forever, and `sort -R` with it. Runs with `--counted` have a
  fixed seed.

## Not there

- No manual pages, translations or time zones. The clock is in UTC.
- No network, so git only knows repositories in this machine. `git clone`, `fetch` and `push`
  work between directories. The programs of git that need Perl are left out (`send-email`,
  `svn` and so on), and so are the example hooks that it copies to each new repository.
- No Python, Lua or others in vim, and no clipboard but the terminal's.
- No debugger. The kernel says where a program faulted, with its registers.
- `cc -shared`, and anything that loads code at run time.
