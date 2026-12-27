# Programs in the guest, and compiling there

The guest boots from a small file tree in memory, with BusyBox. Everything else comes
from read-only disks, whose contents are fetched as they are read:

- **base**: bash, which is then the shell, GNU coreutils, findutils, diffutils, grep,
  sed, gawk, make, patch and less
- also on **base**: doas and shadow, for [accounts](users.md)
- **tools**: vim, tmux and git, and then util-linux, iproute2, curl, SQLite, `file` and `man`
- **dev**: clang, lld and LLVM's `ar`, `nm`, `objdump` and so on, with the headers and
  static libraries of musl, libc++, ncurses and SQLite
- **gdb**: gdb, and a program to try it on ([debugging.md](debugging.md))
- **man**: the manual pages of all these, but not of clang and gdb

All of it is purecap, the compiler included, and so is what the compiler makes.

```sh
cat >hello.c <<'EOF'
#include <stdio.h>
int main() { printf("a pointer has %zu bytes\n", sizeof(char *)); }
EOF
cc -o hello hello.c && ./hello
```

`cc`, `clang`, `c++` and `clang++` need no options: `/usr/bin/clang.cfg` and
`clang++.cfg` have them. The latter leaves out the headers that libc++ includes only
because programs used to rely on it, which halves the time for `<iostream>`; a program
that misses one wants `-U_LIBCPP_REMOVE_TRANSITIVE_INCLUDES`. Use
`make` as usual; `CC` is `cc`. There are no shared libraries. To keep your work, do it
in your home in the page, which the browser keeps ([browser-files.md](browser-files.md)), or
in a directory of the host ([host-files.md](host-files.md)).

Vim is the full kind ("huge"), with its help, syntax files and English spelling, and `vi`
is vim. Nothing is configured, so git asks who you are before the first commit: `git config
--global user.name` and `user.email`. That goes to `~/.gitconfig`, so in the page it is
kept, as `/home` is.

### The smaller programs

- **util-linux** 2.41.3: `mount`, `lsblk`, `findmnt`, `script`, `flock`, `unshare`, `column`,
  `cal` and a hundred others. `su`, `login`, `chsh` and so on are shadow's. Where BusyBox has a
  program of the same name, such as `mount` or `dmesg`, this one is found first. Many are for
  hardware that is not here. What needs root wants `doas`; `mount` is not set-user-id.
- **iproute2** 6.19.0: `ip`, `ss`, `tc`, `bridge` and others, without `devlink`, `rdma` and the
  like, which are for network cards. They work, but there is little to see: the kernel has the
  loopback device and Unix sockets, and no TCP/IP, so not even 127.0.0.1. `tc` shows nothing,
  and `ss` says `Invalid argument` before it finds the Unix sockets another way.
  With `CONFIG_INET=y`, `CONFIG_INET_DIAG=y` and `CONFIG_UNIX_DIAG=y` in
  `linux/cheri/jarvis-cheri.config`, programs can talk over 127.0.0.1, still without any
  network. That was tried, with `curl`, TLS and `ss`, and makes the kernel 0.3 MB larger to
  fetch, of 2.1 MB. It is not turned on.
- **curl** 8.18.0, with TLS by [Mbed TLS][mbedtls] 3.6.5, the smallest of the usual libraries, and
  Mozilla's certificates in `/usr/share/ssl/cert.pem`, 0.2 MB. Without a network it reads
  `file://`, and talks to Unix sockets (`--unix-socket`).
- **SQLite** 3.46.1: the shell `sqlite3`, with everything that is optional but ICU, and
  `sqlite3.h` and `libsqlite3.a` for your own programs (`cc x.c -lsqlite3`). **Not with a
  write-ahead log** where files are from outside, which is `/home` in the page and directories
  of the host: that wants shared writable mappings, so after `pragma journal_mode=wal` all
  that a database says is `disk I/O error`. Nothing is lost: `sqlite3 FILE "pragma
  locking_mode=exclusive" "pragma journal_mode=delete"` turns it off again.
- **file** 5.46.
- **man** is [mandoc][mandoc] 1.14.6, which is one program for `man`, `apropos` and `whatis`,
  needs no groff, and shows pages with `less`. Its index is made when the disk is. For one's own
  pages, `man ./page.1`, or a directory in `MANPATH`.

[mbedtls]: https://www.trustedfirmware.org/projects/mbed-tls/
[mandoc]: https://mandoc.bsd.lv

### How long it takes

The guest runs 100 to 150 million instructions a second, and clang is a big program. These
are from before the hart ran blocks, which made it [a third faster](speed.md) at this. On
the machine that these were measured on (a cloud VM, 4 cores), with nothing in the
cache at first:

| | native | Firefox 162 |
|---|---|---|
| `hello.c`, the first time | 2.1 s | 3.3 s |
| `hello.c`, compiled and linked | 1.5 s | 1.9 s |
| a C file of 1,500 lines, `-O0` / `-O2` | 7 / 19 s | 9 / 23 s |
| C++ with `<iostream>` | 25 s | 34 s |
| Lua 5.4, 24,500 lines, `-O2` | 4 min 30 s | |
| C++20 with `<regex>` and ten other headers, `-O2 -g` | 3 min 40 s | |

Building in a directory of the host is as fast. The guest has 256 MiB of memory for
this; more is `--ram` or `?ram=`.

## Disks

A disk is an EROFS image, `DIR/disks/NAME.img`, where DIR has the kernel. `jarvis-run
linux`, `web/run-linux.mjs` and `web/run-js.mjs` attach every one that is there, and
`--disk FILE` adds others. `--no-disks` leaves them out: then the shell is BusyBox's.

The page can't read an image a little at a time from a server that knows nothing of
it, so `scripts/split-disks.mjs` cuts the images into pieces of 1 MiB, packed, and
named by their contents. The page fetches a piece when the guest reads from it, and
the next one ahead of time. The browser caches them for good, since a piece never
changes. A visitor who does not compile, and who starts none of the tools, fetches only
the table of files of each, 1.3 MB. The first `cc` fetches most of the compiler, about
40 MB.

`/init` puts each disk on `/run/sets/NAME`, and all of them, one over the other, on
`/usr`. The top layer is in memory, so `/usr` can be written to, until the machine
stops. A program is found in `/usr/bin` first and then in `/bin`, which is BusyBox's.

To make another disk, put what is to be in `/usr` into a directory and run
`mkfs.erofs NAME.img DIRECTORY`. No compression: the kernel is built without it, since
the pieces are packed already. There can be eight.

The device is virtio-blk, read-only, `crates/core/src/disk.rs`. The host answers a
request when it can, and the guest runs on meanwhile.

The tools are 87 MB, or 33 MB packed, of which util-linux is 25 and 13. The manual pages are
7 MB, or 2 MB packed. What the page fetches when they are first used, with
some of what they need from `base`, and how long the guest takes, once it has that:

| | Fetched | Native | Firefox 162 |
|---|---|---|---|
| `vim FILE`, with the defaults and syntax colors, to the first screen | 5.0 MB | 1.2 s | 1.8 s |
| `tmux`, the first one, which starts the server | 1.4 MB | 0.6 s | 1.2 s |
| `git`, then `git add` of 200 new files, on `/tmp` and `/home` | 2.4 MB | 0.8 s | 2.9 s |
| the same in a directory of the host | | 2.0 s | 6.9 s |
| `git commit` of them | | 0.1 s | 0.5 s |
| the same in a directory of the host | | 0.6 s | 2.1 s |

And of the smaller ones, for the first of these:

| | Fetched |
|---|---|
| `man ls`; after that, another page adds at most 0.6 MB | 2.3 MB |
| `apropos WORD` | 0.3 MB |
| `file FILE`, nearly all of it the list of what it knows | 3.9 MB |
| `curl` | 1.5 MB |
| `sqlite3` | 1.9 MB |
| `ip`, `lsblk`, `mount`: most of these come with their neighbors | 1.0 to 1.6 MB |

## Building them

```sh
scripts/build-cheri.sh            # the cross compiler, the kernel and the sysroot
scripts/build-sets.sh             # all steps; or name some: base, tools, man, util-linux ...
scripts/check-sets.sh             # tests them natively; or: node, firefox
```

With Nix: `guest-base`, `guest-accounts`, `guest-tools`, `guest-man`, `guest-util-linux`,
`guest-iproute2`, `guest-curl`, `guest-sqlite`, `guest-file`, `guest-gdb`, `guest-llvm`,
`guest-dev`, `cheri-cxx` and `cheri-disks`, all in `cheri-images`.

The guest's clang is as much work to build as the one that builds it. It is compiled with a
profile of what it does in the guest, `linux/sets/llvm.prof.xz`
([speed.md](speed.md#clang-with-a-profile)).

## What had to change

- **LLVM** to run purecap: `linux/sets/llvm.patch`. Nearly all of it is pointers that
  lose their tag: they were kept in integers of another type, such as the arguments of
  clang's messages, which are `uint64_t`, or at unaligned addresses, or in an array of
  bytes. That last one is subtle. An array of 8 aligned bytes can hold a capability, and
  copies of it in memory keep the tag, but as an argument it travels in two integer
  registers. LLVM's tagged pointers, `PointerIntPair`, were made that way.
- **LLVM's code for small atomics.** Reading an `_Atomic unsigned char` or `short` gave a
  number with the wrong sign, in purecap code only. The guest's compiler has the fix.
  The cross compiler does not, so as not to make everybody build it again. As far as
  we know, nothing that it builds here minds.
- **The hart** has `lr.b`, `lr.h`, `sc.b` and `sc.h`, which LLVM uses for those atomics.
- **Variable length arrays.** Another fix that only the guest's compiler has. The cross
  compiler asks for exact bounds, and where the capability format cannot express them,
  the array has no tag. It starts at 513 bytes. `cc` in the sysroot rounds up what goes
  into `alloca()`, and `musl.patch` does so for musl's own arrays. A program
  cross-compiled with a large variable length array still crashes.
- **Where a program is loaded.** The kernel reserves the whole range of a program at once,
  with bounds that are rounded outwards. For one of more than about 2 MB at the usual
  address, that would begin at 0, which may not be mapped. So the linker puts programs at
  4 MB.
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
- **Vim could stop until the next key** after several arrived at once, about 1 time in 20
  right after it started. A look at whether there is more to read became a wait without
  end if a millisecond passed on the way to it, which takes one fetch from a disk here.
- **The console is open for reading and writing** as every program's standard input, since
  tmux writes to it.
- **iproute2** stepped outside of its arrays in two places, which goes unnoticed elsewhere:
  `genl ctrl list` wrote a pointer past the end of one, and `ip addr show type dummy` read what
  is before a word shorter than `_slave`. And `ss` kept a pointer among numbers, where it lost
  its tag (`linux/sets/iproute2.patch`).
- **gawk's persistent memory** is off. It needs 64-bit pointers.
- **The device tree has an `rng-seed`.** Nothing in the machine is unpredictable, so
  `getrandom()` waited forever, and `sort -R` with it. Runs with `--counted` have a
  fixed seed.

## Not there

- No translations or time zones, and no manual pages for C (sections 2 and 3), clang or gdb.
  The clock is in UTC.
- No network, so `curl` cannot fetch anything, and git only knows repositories in this machine.
  `git clone`, `fetch` and `push` work between directories. The programs of git that need Perl
  are left out (`send-email`, `svn` and so on), and so are the example hooks that it copies to
  each new repository.
- No Python, Lua or others in vim, and no clipboard but the terminal's.
- `cc -shared`, and anything that loads code at run time.
