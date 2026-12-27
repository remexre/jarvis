# Purecap Linux on RV32Y

A pure-capability Linux 7.1 boots to a shell on jarvis. Every pointer in the
kernel, in musl and in BusyBox is a 64-bit RV32LYA capability, in the il32pc64
ABI. The RISC-V CHERI Linux tree has no other kind: it supports purecap user
space only under a kernel that is itself purecap.

| Part | Upstream it starts from | Ours |
|---|---|---|
| Compiler | CHERI Alliance LLVM 21, `wip-codasip-cheri-riscv-21` at `e439afc` | `linux/cheri/llvm.patch`: three code generation fixes for 32-bit |
| Firmware | OpenSBI 1.7, unmodified upstream | `linux/cheri/opensbi.patch`: keeps S-mode's capabilities across a call |
| Kernel | CHERI Alliance Linux 7.1, `codasip-cheri-riscv-7.1` at `1acbb05` | `linux/cheri/linux.patch`: RV32, 64-bit capabilities, RVY instructions |
| C library | CHERI Alliance musl at `38bf75b` | `linux/cheri/musl.patch`: the riscv32 port |
| Userland | CHERI Alliance BusyBox 1.36.1 at `33383d1` | unpatched, with the config of the stock image |

The kernel and musl trees are written for RV64 with 128-bit capabilities, with the
older Zcheripurecap instructions in assembly. We found no 32-bit port of either.
The capability model, the system call ABI and nearly all of the C code are theirs.
What we changed is in [What the patches do](#what-the-patches-do).

```sh
scripts/build-cheri.sh            # about an hour, most of it the compiler
target/release/jarvis-run linux --dir target/cheri
node web/run-linux.mjs --dir target/cheri
scripts/check-linux.sh cheri      # both, with scripted input, and compares them
```

## The system call ABI

This is [PCuABI][pcuabi], the CHERI Linux ABI, at a different size. Its spec and
`Documentation/cheri/pcuabi.rst` in the kernel tree are the reference for
anything not said here. Where the port had to choose, it says **chosen here**.
`linux/cheri/abitest.c` checks the claims marked ✓, in the guest.

[pcuabi]: https://git.morello-project.org/morello/kernel/linux/-/wikis/Morello-pure-capability-kernel-user-Linux-ABI-specification

### Registers

`ecall`, with the number in `a7`, arguments in `a0` to `a5`, and the result in
`a0`. The numbers are those of rv32: 64-bit `time_t` calls only, `mmap2`, no
`brk`.

- **A pointer** is one register holding a capability.
- **An integer** is one register. The kernel uses its address and ignores the
  rest. ✓
- **A 64-bit integer** takes two registers, low half first, as on plain rv32
  (**chosen here**; rv64 never had to). There is no even-register rule. ✓
  Loff_t arguments of `pread64`, `pwrite64`, `ftruncate64` and friends are the
  ones that matter.
- **A result** is an integer, except from `mmap`, `mremap` and `shmat`, which
  return a capability. Errors are -1 to -4095 as usual, untagged.
- All other registers survive, tags included. ✓ `ddc` belongs to the process and
  starts out null. ✓

### Pointers in memory

A pointer in a struct is a capability: 8 bytes, 8-aligned, with its tag in the
tag memory. ✓ `long` and `size_t` stay 4 bytes. So structs with pointers change
from plain rv32, and the ones that hold pointers in `__u64` fields do not: a
capability is exactly that wide.

| Struct | Size | Layout, offset in bytes |
|---|---|---|
| `iovec` | 16 | `iov_base` 0, `iov_len` 8 |
| `msghdr` | 48 | `msg_name` 0, `msg_namelen` 8, `msg_iov` 16, `msg_iovlen` 24, `msg_control` 32, `msg_controllen` 40, `msg_flags` 44 |
| `epoll_event` | 16 | `events` 0, `data` 8 |
| `sigaction` (kernel's) | 24 | `sa_handler` 0, `sa_flags` 8, `sa_mask` 12; no `sa_restorer` |
| `sigevent` | 64 | `sigev_value` 0, `sigev_signo` 8, `sigev_notify` 12 |
| `stack_t` | 16 | `ss_sp` 0, `ss_flags` 8, `ss_size` 12 |
| `siginfo_t` | 128 | `si_signo` 0, `si_errno` 4, `si_code` 8, `si_addr` 16; `si_pid` 16, `si_uid` 20, `si_value` 24 |
| `ucontext_t` | 960 | `uc_flags` 0, `uc_link` 8, `uc_stack` 16, `uc_sigmask` 32, `uc_mcontext` 160: `pcc`, `c1` to `c31`, `ddc`, then room for FP state |
| `robust_list_head` | 24 | `list` 0, `futex_offset` 8, `list_op_pending` 16 |
| `auxv` entry | 16 | `a_type` 0, `a_val` or `a_ptr` 8 |
| `clone_args`, `iocb`, `io_uring_sqe`, `io_uring_cqe` | 88, 64, 64, 16 | as on plain rv32 |
| `timespec`, `stat`, `flock` | 16, 128, 32 | no pointers; as on plain rv32 |

`linux/cheri/layout.c` prints these.

### What the kernel does with a pointer

The kernel reads and writes user memory **through the capability it was given**.
The hardware makes the check, so a call can do no more with a pointer than the
caller could.

- Untagged, sealed, without the permission, or an integer: `EFAULT`. ✓
- Past the bounds: `EFAULT`, or a short count if some of it was done and the call
  can return one. A string must end inside its bounds. ✓
- The same goes for every pointer inside a struct, and for `argv` and `envp` in
  `execve`. ✓

**Tags.** Copying data between a process and the kernel strips tags, so
capabilities do not go through pipes, files or sockets. ✓ The kernel keeps them
where it stores a pointer to hand back: signal handlers and `sigaltstack` ✓,
`si_value` from `sigqueue` to oneself and from POSIX timers ✓, `epoll` data ✓
(all 64 bits of it, if it is not a pointer ✓), robust lists and TLS. A `sigqueue`
from another process delivers the address alone. ✓

### Memory

Owning a mapping is a permission. `mmap` returns a capability bounded to the
mapping, with the permissions that `prot` asks for and a software permission,
**VMEM** (SDP bit 0, `0x40` in `YPERMR`). ✓ That is what gives the right to change
the mapping:

- `munmap`, `mprotect`, `mremap`, `madvise` and the like need a tagged capability
  with VMEM whose bounds cover the pages, or fail with `EINVAL`. ✓ So `malloc`
  can hand out pointers that cannot unmap its heap.
- `MAP_FIXED` replaces mapped pages when `addr` is such a capability. With a plain
  address, it works only where nothing is reserved, and otherwise fails with
  `ERESERVATION` (192). ✓
- `mprotect` cannot add a permission that the capability lacks. ✓ To map now and
  enable later, pass the most you will want as `PROT_MAX(x)`, which is
  `x << 16`. ✓
- `mremap` returns a new capability, and moves tags along. ✓
- Unmapping part of a mapping leaves a hole that stays reserved until all of the
  mapping is gone. Nobody can map anything there, not even its owner, who gets
  `ENOMEM`. ✓

A length that a capability cannot bound is rounded up, and the address is aligned
to match. For whole pages, bounds are exact up to 512 KiB.
1 MiB + 4 KiB gets bounds of 1 MiB + 16 KiB. ✓ The extra is reserved and not
mapped.

Private and shared anonymous memory hold tags, and so do private file mappings.
✓ `fork` and copy-on-write keep them. ✓ A shared mapping of a file is returned
without the C and LM permissions, and drops them. ✓

RV32LYA cannot encode every set of permissions. In particular **X needs either W
or all of R, C and LM** (**chosen here**): `PROT_EXEC` without `PROT_WRITE` yields
R, X, C and LM, whatever else was asked for. The page tables still enforce `prot`
as asked, so an execute-only page still cannot be read. ✓

### Starting a program

| Register | Holds |
|---|---|
| `a0` to `a3` | `argc`, `argv`, `envp`, `auxv`; each pointer bounded to its array ✓ |
| `sp` | the stack, without VMEM ✓ |
| `pcc` | the program's text; no W and no ASR ✓ |
| `ddc` | null ✓ |

The strings are bounded one by one. ✓ `argc` and the arrays are also on the stack
in the usual place, but use the registers: `sp` need not reach them in other
implementations. The stack's bounds cover all that is set aside for it to grow
into, 130 MiB here, and not just what is mapped.

A static program starts with no valid pointers in its data. It has to build them
from `__cap_relocs` before it can use a global, from these:

| `auxv` entry | Number | Capability |
|---|---|---|
| `AT_CHERI_EXEC_RW_CAP` | 60 | the program's data, R W C and VMEM ✓ |
| `AT_CHERI_EXEC_RX_CAP` | 61 | the program's text and read-only data, R X C and VMEM ✓ |
| `AT_CHERI_INTERP_RW_CAP`, `_RX_CAP` | 62, 63 | the same for a dynamic linker |
| `AT_CHERI_STACK_CAP` | 64 | the stack, with VMEM ✓ |
| `AT_CHERI_SEAL_CAP`, `AT_CHERI_CID_CAP` | 65, 66 | null here ✓ |
| `AT_ARGC`, `ARGV`, `ENVC`, `ENVP` | 80 to 83 | what `a0` to `a2` hold |

A purecap ELF has `EF_RISCV_RVY` (`0x40`) in `e_flags`; that is what the RVY
compiler writes. The kernel here runs nothing else, and says `ENOEXEC`. ✓

### Signals

A handler gets the usual three arguments, with `sp` still the interrupted stack
or the alternate one, in its bounds. ✓ `ra` points at the vDSO's `rt_sigreturn`.
The context holds whole capabilities, and `rt_sigreturn` puts them back, sealed
ones too. ✓

A capability violation is `SIGSEGV` with `si_code` 14, `SEGV_CAPACCESSERR`, and
`si_addr` the address used. ✓ The other CHERI codes (10 to 13: tag, seal, bounds,
permission) are never used here: the hart says only that a fetch, load or store
was refused, not why.

## What the patches do

- **Kernel, about 50 files.** Assembly in RVY's instructions, through a generated
  header that maps the older names. Trap causes 32 to 36. Boot, `pt_regs` and
  usercopy at 8 bytes a register. Sv32 page tables under a purecap kernel. Kernel
  capabilities cover `0x9c000000` up, and user ones 0 to `0x9e000000`: a 10-bit
  mantissa cannot split them at `TASK_SIZE`, `0x9c800000`. The page tables and
  `access_ok` do. One- and two-byte atomics turn interrupts off, so it is
  single-hart only.
- **Kernel, in generic code.** `futex_key` let a pointer overlap the NUMA node on
  32-bit. A u64 system call argument took one register. The rest is layout and
  type fixes to get it to compile.
- **Firmware.** OpenSBI runs in integer mode, where saving a register strips its
  capability, so an SBI call would have destroyed the kernel's registers. A
  wrapper around its trap handler saves them whole and puts them back.
- **musl.** `setjmp`, `clone`, signals, TLS, start-up and system calls for
  riscv32; and `memcpy` and `memmove` that keep tags, and go by words, as `memcmp` does. `free()` of more than 128 MB
  crashed: the alignment that its bounds need did not fit a 16-bit field. Since then programs
  have an allocator of our own ([malloc.md](malloc.md)), and that fix is for musl's.
- **Compiler.** Pointer differences wider than an address, 128-bit shifts through
  the stack, and one unselectable builtin crashed it.

jarvis itself needed one change: its device tree now says `y` and `zyhybrid`.

The kernel also has `linux/js/linux.patch`, a driver for
[JavaScript processes](js-processes.md). It does nothing in the runs below, which
have no host for them. `linux/js/hvc.patch` makes the console that the page's
[terminal](terminal.md) uses cheaper; the runs below use the serial port.
`linux/cheri/exec.patch` is there to [start programs faster](speed.md#starting-programs).

## Results, 2026-12-25

Steps, clocks and the machine are as in [linux.md](linux.md).

| Run | Native | wasm under Node 22 |
|---|---|---|
| Boot to a shell and power off, `--counted` | 49,091,322 steps, 1.1 s | the same steps, 1.2 s |
| `scripts/check-linux.sh cheri` | 1,326,397,491 steps, 23 s | the same steps, 28 s |

The second runs `linux/cheri/abitest.c` (75 checks), what `linux/selftest.c` has
that applies here (13), and the BusyBox commands of `linux/check.txt`. All pass,
native and wasm print the same bytes, and they end with the same RAM hash. The
sums and hashes are those the stock kernel gives.

Against Sail, comparing every register, CSR, tag and byte of RAM. The kernel in
these two runs says `#2` in its version and has another build id, and is otherwise
the same to the byte:

| Model | Part | Result |
|---|---|---|
| stock | firmware and kernel, up to the death of the first program | all 30,918,908 steps agree: 5.5 million in M, 25.3 in S |
| patched to match the profile ([sail-check.md](sail-check.md)) | the same, `/init`, the shell and `abitest`, to power-off | all 51,299,566 steps agree: 5.5 million in M, 43.8 in S, 1.9 in U |

The kernel has gained virtio and 9p since. With them, but no device on the bus, its
first 31,482,604 steps agree with stock Sail: 5.5 million in M, 25.9 in S, and
37,634 in U. With the change for debuggers ([debugging.md](debugging.md)) too, the boot
and `linux/gdb/ptracetest.c`, to power-off, agree with the patched model: all 51,864,371
steps, 5.6 million in M, 43.2 in S and 3.0 in U. Of 18,998 more, which read or write a
device, only the results were taken over.

Stock Sail always has Zylg. This kernel does not know about it and gives programs
stacks that are local, so the first one dies there. jarvis has no Zylg. The
patches to the other model are our reading of the draft, so for user space this is
a check against ourselves in part.

`scripts/build-cheri.sh` has been run from nothing in a fresh clone, compiler
included. It gave the same firmware, kernel and root filesystem to the byte as the
ones first measured here, which had no JavaScript driver yet.

## What this does not test

- **`execve` of anything dynamic.** There is no shared musl for riscv32 yet, so
  the dynamic linker's half of the start-up ABI is unused.
- **Core dumps, `io_uring`, `aio`, System V IPC and sockets.** They
  compile, or are configured out. The struct sizes above are from the headers.
- **The rest of the PCuABI spec.** `pcuabi.rst` lists where upstream's kernel
  falls short of it. The one that matters most: calls that act on another process
  do not check capabilities as the spec says.
- **More than one hart, floating point, vectors.** There are none.
- **Capability permissions in page tables.** They are optional and nonstandard on
  jarvis, and off. A shared file mapping's lack of C is all that keeps tags out
  of it.
- **Browsers other than Firefox 162** on Linux, where it boots to a shell
  (`web/browser.mjs`). The comparisons above are under Node.
- **Revocation.** Nothing stops a stale pointer to memory that `malloc` reused.
