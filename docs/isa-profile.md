# jarvis ISA profile, v0 draft

jarvis is a software RISC-V machine with CHERI. jf4j is a hardware one. jf4j
programs are recompiled to run on jarvis, so the two have to agree on what
source code can observe, and on nothing else. This profile is in two parts:

- **Part 1, shared**: the unprivileged side. Each item is *required* for source
  compatibility, or *nice to have*.
- **Part 2, jarvis only**: privilege modes, paging, CSRs. jf4j has no paging and
  never runs Linux, so nothing here constrains it.

The capability format is decided: RV32LYA on both machines (2026-12-24). The one
item still marked **[provisional]** is a default that jf4j's toolchain has yet to
confirm.

**Pinned specification**: `riscv/riscv-cheri` at
`ff61206b1ad8d24b156fd961f1ec1096b06e3bd4` (2026-12-24, working towards
v0.9.12), called "the draft" below. RV32Y sits outside the draft's v1.0
ratification package, so it can still change. `docs/sail-check.md` says how the
core was checked, and against what.

## Part 1: shared with jf4j

| Item | Choice | Level | Why |
|---|---|---|---|
| Base | RV32Y, little-endian, 32 registers | required | the point of both machines |
| Capability format | RV32LYA: 64 bits plus tag, 10-bit mantissa | required | see below |
| Pointer size | `void *` and `uintptr_t` are 8 bytes, 8-byte aligned; `size_t`, `long` and `ptraddr_t` are 4 | required | follows from the format |
| C ABI | purecap `il32pc64`, soft float **[provisional]** | required | the RV32 purecap ABI that CHERI LLVM already names |
| M | yes | nice to have | the compiler can call helpers instead |
| A (Zaamo, Zalrsc) | yes, including `lr.y`, `sc.y`, `amoswap.y` | required for threads | C11 atomics on pointers need the `.y` forms |
| `lr.b`, `lr.h`, `sc.b`, `sc.h` | yes | required for threads | 8 and 16 bit C11 atomics. They can't be made from `lr.w`, which could reach outside the bounds. Neither A nor the draft has them, but the Sail model does, and LLVM uses them for purecap code |
| Zicsr, Zifencei | yes | nice to have | user code rarely names them |
| C (Zca and its RVY forms) | yes | nice to have | code density only; recompiling hides it |
| F, D, V, B | no | — | nothing needs them yet; adding one later breaks nothing |
| Zylg (local/global) | no | — | the draft warns that its encoding will change |
| Zyhybrid (integer mode) | not used by shared code | — | jarvis has it, jf4j need not; the core runs both ways |

### Why RV32LYA

The draft defines four RV32 formats. Three are CHERIoT's, which trade away
out-of-bounds pointer range and bounds precision for embedded use. RV32LYA is
the general-purpose one, and what the draft's Sail model implements. Using one
format on both machines makes the rest of this part line up by construction.

A different format on jf4j would still allow recompiling, as long as pointers
stay 8 bytes. What would differ is everything in the next section.

### What C code can observe

- **Precision.** Objects up to 511 bytes get exact bounds at any address. Beyond
  that, base and length must be multiples of a power of two that grows with the
  length: 8 bytes at 512, 64 at 4 KiB, 1 KiB at 64 KiB, 16 KiB at 1 MiB.
  `yamask` returns the mask. Allocators and linkers must round with it.
- **Range.** A pointer may leave its object and come back if it strays by less
  than a quarter of the object's length, or 256 bytes if that is more. Further
  out, its tag clears. The compiler may assume no more than C allows.
- **Permissions**: R, W, X, C (load and store capabilities), LM (loaded
  capabilities keep W), ASR (system registers), and two software-defined bits.
  Only some combinations exist, and clearing one can clear others: without LM,
  a pointer with C loses W; without R it loses C and X. Code must read the
  result with `ypermr`, and never assume it.
- **Sealing**: sealed entries only. Link registers are sealed, and a jump with a
  zero offset unseals. There are no object types to allocate.
- **Raw metadata** (`yhir`) is the same on both for data pointers. The infinite
  capability differs: Zyhybrid spends an encoding on the pointer mode.
- **Traps**: a failed check raises cause 32 (fetch), 33 (load) or 34 (store and
  AMO). How that reaches a program is up to each OS.
- **Inline assembly** may use any Part 1 instruction. It must not use
  `ymoder`, `ymodew`, `ymodesw*` or `ddc`, and must not build metadata by hand
  with `yhiw` other than by copying it with `yhir`.

### Where recompiled code can still see a difference

| Behaviour | jarvis | jf4j |
|---|---|---|
| Misaligned scalar load/store | works, not atomic | undecided; portable code avoids it |
| Misaligned capability access | access fault | the same, from the draft |
| Tags in shared or file mappings | may be stripped, once the kernel uses the PTE bits in Part 2 | never; no paging |
| Low and high addresses | unmapped page or kernel, so a page fault | whatever memory map it has |
| `cycle`, `time`, `instret` | the kernel decides | undecided |
| `utidc` (thread pointer CSR) | present; writing it needs ASR | leave it to the thread library |

## Part 2: jarvis only

| Item | Choice | Why |
|---|---|---|
| Modes | M, S, U | what Linux needs |
| Zyhybrid | yes | a stock rv32 kernel boots in integer mode (docs/linux.md) while the purecap port is under way, and the Sail model always has it |
| Counters | Zicntr; Zihpm counters read as zero | Linux reads the first; nothing needs the second |
| Sstc | yes | supervisor timers without a trip through M-mode |
| Paging | Sv32, 9-bit ASID, and 32-bit physical addresses | wasm32 cannot back more memory than that |
| A and D bits | Svade: a clear bit faults | simple, and Linux copes |
| Misaligned scalar access | supported; split into aligned pieces, lowest first | cheap in software; the kernel need not emulate it |
| PMP, Smepmp | none; their CSRs do not exist | nothing to protect below S-mode |
| H, debug, triggers | none | no use for them |
| Endianness, XLEN, `misa` | fixed: `misa` reads 0x41141105 | |

**Physical addresses.** Sv32 can name 34 bits. A leaf or pointer PTE with either
of its top two PPN bits set gives an access fault, and `satp.PPN` keeps 20 bits.

**Interrupts.** The PLIC drives `mip.MEIP` and `mip.SEIP`. SEIP reads as the line
or software's own bit. CSRRS and CSRRC on `mip` write back only the latter.

**Traps.** `medeleg` can delegate causes 0 to 9, 12, 13, 15 and 32 to 36.
`mideleg` covers the three supervisor interrupts. `mtval` and `stval` hold the
instruction bits for an illegal instruction, the address for memory faults, and
zero for cause 32. `mcause` and `scause` hold the interrupt bit and 6 bits of
cause. `mtvec` and `stvec` allow direct and vectored modes.

**Extended CSRs.** `xtvec`, `xscratch` and `xepc` widen to capabilities. `utidc`,
`stidc`, `mtidc` and `ddc` are new. Writing a malformed capability to any of them
clears its tag. `menvcfg.Y` and `senvcfg.Y` gate the CHERI instructions for the
modes below.

**Memory.** Only RAM holds tags, page tables and reservations, or accepts AMOs
and capability accesses. Elsewhere those raise access faults. An `sc` succeeds
only at the exact physical address of the last `lr`.

**Reset.**

| State | Value |
|---|---|
| Mode, `satp`, interrupts | M, bare, all disabled |
| `pcc` | the infinite capability in integer mode, at the reset pc |
| `mtvec`, `mepc`, `stvec`, `sepc`, `ddc` | the infinite capability, address 0 |
| other capability CSRs and registers | null |
| `menvcfg.Y`, `senvcfg.Y` | 0 |

A purecap program starts with `ymodeswy`, then derives everything from `pcc`.

### Capability bits in Sv32 PTEs (nonstandard, off by default)

The draft gives RV32 page tables no capability control: "As RV32Y has no field
allocated in the PTE, capability loads and stores operate as normal." A kernel
then cannot stop tags crossing a shared mapping, find the pages that hold
capabilities, or trap on loads for revocation. RV64Y has PTE bits for all of
this.

With 32-bit physical addresses, PTE bits 31 and 30 are free. This design is
jarvis's own invention, not from the draft:

- **Bit 31, Y.** When clear, loads through the page return cleared tags, and
  storing a tagged capability raises cause 36. The kernel can start pages with
  Y clear and use that fault to learn which pages hold capabilities.
- **Bit 30, YRG.** When Y is set and this differs from the current generation for
  the page's owner, loading a tagged capability raises cause 35.
- **CSR 0x5C0, S-mode.** Bit 0 turns the bits on, bit 1 is the user
  generation, bit 2 the supervisor generation. At reset it is 0, and
  translation is plain Sv32.

The causes and their priorities copy RV64Y's, so kernel code for one can serve
the other. The CSR exists only when the core is built with `pte_caps`.

## Where this departs from the draft, or fills a gap

1. The PTE bits above are nonstandard. Everything else picks among choices that
   the draft or the base manuals leave open.
2. The draft disagrees with itself about `c.addi rd, 0` and the zero-shift
   `c.slli`, `c.srli` and `c.srai` with `rd` not `x0`. Its RVY chapter (changed
   in #1332) and the note under the hint table make them NOPs; the C chapter's
   text still calls all four reserved. jarvis follows the RVY chapter, in
   both pointer modes.
3. `sc.y` to an address with no RAM faults even when the reservation is already
   lost, as `sc.w` does.

## Toolchain status

The CHERI Alliance's LLVM branch `wip-codasip-cheri-riscv-21`, at `e439afc`, builds
C for this profile: `-march=rv32ymac_zyhybrid -mabi=il32pc64`. It needs three
small fixes for 32-bit, in `linux/cheri/llvm.patch`. `scripts/build-cheri.sh
toolchain` builds it. It has compiled a Linux kernel, musl and BusyBox that run on
the hart, so the encodings those use agree with the pinned draft. Anything they
do not use has not been compared. The other guest programs use `.insn` with stock
clang.

Two things about it to know when writing code:

- It marks a purecap ELF file with `EF_RISCV_RVY` (`0x40`) and not with the older
  CHERI flags.
- RV32LYA has no encoding for X and ASR without W, so code that must reach system
  registers through PCC can also write through it. A kernel's text is one such
  case. User code needs neither.
