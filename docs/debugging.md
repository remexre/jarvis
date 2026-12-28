# Debugging in the guest

gdb runs in the guest and debugs purecap programs there. It is on a disk of its own,
`gdb` ([userland.md](userland.md)), with a program to try it on:

```sh
cd /usr/share/gdb/example
gdb list
(gdb) break sum
(gdb) run
Breakpoint 1, sum (n=0x946e7080 [V:0000:C:rw.C.l..:0:.:0x946e7080-0x946e7098]) at list.c:24
(gdb) next
(gdb) print *n
(gdb) info registers csp pcc
(gdb) finish
```

`list 8` writes past the end of what `malloc()` gave it. `run 8` stops at that line with a
segmentation fault, and `print list` shows the bounds that it broke.

For a program of your own, compile with `-g`, and with `-O0` if you want to see every
variable: `cc -g -O0 -o hello hello.c`. `gdb PROGRAM`, `gdb --args PROGRAM ARGUMENT...`
and `gdb -p PID` all work, and so does `layout src`, which shows the source above the
prompt. A program can also come from the host, with `--mount`
([host-files.md](host-files.md)):

```sh
cc=$(nix build .#cheri-sysroot --no-link --print-out-paths)/cc
$cc -g -o ~/src/hello ~/src/hello.c
nix run . -- --mount ~/src        # then gdb /mnt/hello
```

gdb finds the source by the path the compiler saw. `directory /mnt` helps if it can't.

**From outside,** with a file of commands and no one at the prompt, gdb can say where a program
faulted. [`examples/playground`](../examples/playground/run.gdb) runs what is typed on its page that
way: `nix run .#playground`.

## Reading a capability

gdb prints one as its address and, in brackets, the rest, in the same order as the kernel
does when a program faults:

```
0x946e7080 [V:0000:C:rw.C.l..:0:.:0x946e7080-0x946e7098]
```

| Part | Here | What |
|---|---|---|
| tag | `V` | `V` if it has one, `I` if it was lost |
| software permissions | `0000` | bits that programs give a meaning. This format has the first two |
| mode | `C` | `C` for capability mode; data has this too |
| permissions | `rw.C.l..` | read, write, `x`ecute, load and store `C`apabilities, `a`ccess to system registers, `l`oad ones that can store. `s` and `e` are not in this format |
| level | `0` | not in this format |
| seal | `.` | `S` if sealed, as return addresses are |
| bounds | `0x946e7080-0x946e7098` | the end is the first byte outside |

What the format does not have, gdb shows as clear and the kernel as set, so in the
kernel's messages the same one reads `[V:0011:C:rw.C.lse:1:.:0x946e7080-0x946e7098]`.

- `$ca0`, `$csp`, `$cra`, `$pcc` are whole registers; `$a0`, `$sp`, `$pc` their addresses.
- `set var $a0 = 5` moves the address and leaves bounds and tag alone, as long as the
  bounds allow the new address. `set var $ca0 = $ca1` copies all of it.
- `set var p->next = q` copies a pointer in memory with its tag.
- `print f(p)` passes `p` with its tag, or without if the program lost it, and then the
  call faults as the program would. All registers are as they were afterwards.
- `print f(&x)`, `print f("text")` and calls with structures work too. A pointer that gdb
  makes has the bounds of the whole stack, or of the memory mapping that it points to, and
  not of `x`, so a call may get away with what the program would not.

## What a debugger may write

Memory that a debugger writes loses its tags, and the kernel gives a register no more
than it had. That is too little: to put back the registers after `print f(p)`, gdb needs a
capability that is no longer anywhere. So `PTRACE_SETREGSET` and `PTRACE_POKECAP` do this
with a capability that is to have a tag (`linux/gdb/linux.patch`):

1. If the register or the memory has the same one already, it stays.
2. If it is within what is there, it is made from that.
3. If it is within what a program can have at all, and the debugger could trace the
   process with `CAP_SYS_PTRACE`, it is made from that. Root in the guest can, and so can everybody
   while `cheri.ptrace_forge_cap` is 1.
4. Otherwise it is written without its tag.

So such a debugger can make any capability that the process could have been given by the kernel,
and nobody can make one to the kernel's memory. `linux/gdb/ptracetest.c` checks all four.

The switch is off in the kernel, and `/init` turns it on when [`user`](users.md) logs in, or gdb
could not call functions there. It does not change who may trace what: only one's own
processes, and none that are set-user-id. `doas sysctl -w cheri.ptrace_forge_cap=0` turns it off.
Linux for Arm's Morello has one of the same name.

## What it costs

On a cloud VM with 4 cores:

| | Native | Firefox 162 |
|---|---|---|
| Starting gdb on the example | 0.6 s | 0.9 s, the first time 1.2 s |
| The same, to a breakpoint and a backtrace | 0.9 s | 1.4 s |
| Single steps, and so also watchpoints | 92 instructions a second | 54 |

It takes 13 MB of the guest's memory with the example, which is small.

The disk is 12 MB. The page fetches 0.3 MB of it when it boots and 4.6 MB more when gdb is
first started.

## What does not work

- **Pointers that gdb makes**, such as `&x`, are written into the program without a tag:
  after `set var p = &x` it faults when it uses `p`. `set var p = q` is fine.
- **A `const int &`** does not take a variable in a call, only an `int &` does. That is so
  in any gdb. A `const` reference to a structure is fine.
- **Watchpoints are slow**, as there are no debug registers. gdb runs the program one
  instruction at a time. `hbreak`, `rwatch` and `awatch` do not work at all, and a
  program does not go on until you `delete` them.
- **`catch syscall`**: this gdb has no table of the system calls for RISC-V.
- **Core dumps.** gdb does not write or read them.
- **Thread-local variables**, `errno` too. There is no libthread_db for musl. Threads
  themselves work.
- **Python**, and pretty-printers with it, so a `std::vector` shows as it is.
- **Shared libraries** were not tried. There are none.

## Checking it

`gdbcheck` in the guest. If the compiler's disk is there, it also writes three programs in C
and C++, compiles them with `cc -g` and debugs those, which takes two or three minutes.
From outside, natively and in wasm:

```sh
scripts/check-gdb.sh              # or: node, firefox
```

With Nix: `nix build -L .#guest.gdb`, and the checks `gdb` and `gdb-firefox`.

The disassembler was compared with LLVM's over bash and gawk, 468,371 instructions. They
differ in how they write 22 fences. Its decoding of capabilities was compared with the
hart's, for 2 million random ones, with no difference in base, top or permissions.

## Where it comes from

The CHERI Alliance's gdb 14.1, branch `codasip-cheri-riscv`, which reads RVY capabilities
of 64 and 128 bits. Built for a 32-bit machine it did not start, and it did not know this kernel.
`pkgs/gdb/gdb.patch` begins with a list of what we changed.

gdb is larger than 8 MB, and at that size bounds come in steps of 128 KiB. lld puts a
static program at 0x10000, where the kernel cannot give it a capability to exactly
itself, and it is killed before it starts. `-Wl,--image-base=0x100000` avoids it.
