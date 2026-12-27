# Checking the hart against the Sail model

`crates/cosim` runs the Rust hart and the Sail model side by side. After every
step it compares the whole architectural state: 31 registers with metadata and
tags, `pcc`, the privilege mode, every CSR the profile has, the timer and the
LR/SC reservation. Memory and its tags are compared at the end of each test.

**Reference**: `CHERI-Alliance/sail-riscv` at
`f76bb1985d22a779e1131002617d06ddb9cbee3b`, built with Sail 0.19.1 and configured
by `crates/cosim/sail/rv32y.json`. This is the model behind the draft, but not
the same thing as the draft: see the differences below.

Three builds are used:

- **stock**: the model as published. It always includes Zylg and Zyhybrid. The
  hart runs with both on, and with its `sail_compat` switch set so that it
  follows the model where the two differ on purpose.
- **profile**: the model patched to match `docs/isa-profile.md`. Zylg is gone
  (`no-zylg.patch`), and the three deliberate differences are changed to what
  the profile says (`follow-draft.patch`): two from the draft, and FS and VS by
  choice. The hart runs exactly as jarvis ships it.
- **purecap**: the same without Zyhybrid (`no-zyhybrid.patch`): no integer mode,
  no `ddc`, no mode instructions. This is what a purecap-only jf4j would be.

**How far to trust the patched builds.** The patches are this project's reading
of the draft, by the same author as the hart. They show that the hart does what
that reading says, and that nothing else changed along the way. They can't show
that the reading is right. Only stock is independent. The three patches come to
about 80 changed lines, so checking them against the draft by eye is
practical.

## Results, 2026-12-24

| Run | Result |
|---|---|
| Random, stock | 2,299,929 steps over 40,000 tests, no mismatch (seeds from 1000000000) |
| Random, profile | 2,324,683 steps over 40,000 tests, no mismatch (seeds from 2000000000) |
| Random, purecap | 4,576,182 steps over 80,000 tests, no mismatch (seeds from 3000000000 and 4000000000) |
| Reset state, all three | agrees, setting aside the pc and `mtimecmp` |
| riscv-tests rv32 `ui um ua uc mi si`, `p` variants, stock | 72 of 73 pass in lockstep |
| riscv-tests rv32 `ui um ua uc`, `v` variants, profile | 58 of 58 pass in lockstep |
| `guest/purecap.S`, profile | agrees for 300,000 steps |
| `guest/purecap.S` without the mode switch, purecap | agrees for 300,000 steps |

The odd one out is `rv32mi-p-breakpoint`. It needs the debug trigger CSRs, which
the profile does not have. It also fails outside lockstep, natively and in wasm,
where the other 130 programs pass. riscv-tests are integer-mode programs, so they
can't run on the purecap build. It has the random tests and one program.

A random test is a random starting state, 64 KiB of random memory and up to 100
steps. The generator leans towards states that get past the first check. About
64% of all steps retired an instruction; the rest trapped or took an
interrupt. Tests vary between running with the hart's TLB and without.

**Would it notice a bug?** `scripts/mutants.py` plants bugs in the hart, one at a
time, and runs the random tests on each. All are caught:
21 of 21 on stock, 26 of 26 on profile and 32 of 32 on purecap. The extra ones
undo the three deliberate differences or put parts of Zyhybrid back. One of
those only shows up in the reset state. Earlier versions of the
generator missed several, which is why it is shaped the way it is. These are
bugs someone thought of; it says little about the others.

## Linux, 2026-12-25

`jarvis-cosim ... linux` boots an unpatched rv32 kernel in lockstep with stock.
The whole boot agrees, and so does a sample of a self-test: 56 million steps in
all, with the hart's TLB on. [linux.md](linux.md) has the numbers. Sail has no
devices, so an instruction that touches one runs on the hart alone and Sail then
takes over its registers.

The hart gained external interrupts for this, so the random tests ran again on
stock: 2,301,519 steps over 40,000 tests, no mismatch (seeds from 5000000000),
and 21 of 21 planted bugs still caught. The profile and purecap builds and
riscv-tests were not run again.

## The faster hart, 2026-12-25

The hart now keeps instructions decoded, by physical page, and the bounds of the
capability in each register. Checked again after that:

| Run | Result |
|---|---|
| Random, stock | 686,404 steps over 12,000 tests, no mismatch |
| Random, profile | 2,322,313 steps over 40,000 tests, no mismatch |
| CHERI Linux with `abitest` and `linux/check.txt`, profile | 33 windows of 400,000 steps, one every 40 million, all agree |
| Planted bugs, stock | 21 of 21 caught |

The purecap build and riscv-tests were not run again. What could go wrong in
particular is code that changes under the decoded copy: `crates/core/tests/code_cache.rs`
has a test for each way that it can.

## Blocks, 2026-12-26

The hart now runs whole blocks of decoded instructions ([speed.md](speed.md)). In lockstep
it takes one step at a time, which is a block cut short after the first instruction. So there
is a second comparison, without Sail: `jarvis-cosim ... bursts` runs each random program one
step at a time and again in runs of up to 60 steps, and compares registers, CSRs, memory and
tags at the end.

| Run | Result |
|---|---|
| Random, stock | 2,271,586 steps over 40,000 tests, no mismatch (seeds from 8000000000) |
| Random, profile | 2,314,146 steps over 40,000 tests, no mismatch (the same seeds) |
| Random, purecap | 1,141,066 steps over 20,000 tests, no mismatch (seeds from 9000000000) |
| Single steps against runs, all three configurations | 60 million steps over 300,000 tests, no difference |
| CHERI Linux with `abitest` and `linux/check.txt`, profile | 22 windows of 400,000 steps, one every 60 million, all agree |
| The same to power-off, `--counted`, old hart against new | the same 1,337,066,645 steps and RAM |
| Planted bugs | 31 of 31 caught on stock, 37 of 37 on profile, 43 of 43 on purecap |

Ten of the planted bugs are in what is new. Five of those need a program that no random one is
like, such as a page that is data, then code, then data again, so tests in
`crates/core/tests/code_cache.rs` catch them. riscv-tests were not run again.

## Compiled code, 2026-12-26

The wasm hart compiles hot code to WebAssembly ([speed.md](speed.md)). Sail cannot run beside
that, so the interpreter, which was checked against Sail, is the reference:
`scripts/check-jit.mjs` runs random programs with loops, calls, trap handlers and code that
changes on the interpreter and compiled, in the wasm build, and compares registers, CSRs,
memory, tags and the number of steps.

| Run | Result |
|---|---|
| Compiled against interpreted | 119 million steps over 60,000 programs, 734,000 functions compiled, no difference |
| The same, where the browser refuses to compile after a while | no difference over 1,000 programs |
| CHERI Linux with `toolcheck vim` to power-off, `--counted` | the same 2,342,094,598 steps and RAM with nothing compiled and at thresholds from 500 to 200,000 |
| Planted bugs | 29 of 29 caught |

The interpreter changed a little for this, so it was checked again:

| Run | Result |
|---|---|
| Random, stock, profile and purecap | 6,906,413 steps over 120,000 tests, no mismatch (seeds from 24000000000) |
| Single steps against runs, all three | 36 million steps over 180,000 tests, no difference (with programs that loop and call) |
| Planted bugs | 32 of 32 caught on stock, 38 of 38 on profile, 44 of 44 on purecap |

The random programs found one bug that Linux had not shown: after a page of code changed, a
jump could still reach a compiled function that contained the old code of that page. Another
came up by compiling nearly everything in Firefox: the compiler stopped at a loop entered
from two places when one was the return of a call. The random programs have those now too.

## Whole functions, 2026-12-26

Compiled code now goes by [profiles](speed.md#profiles), has whole functions with calls between
them, and decodes some bounds itself. So `crates/core/src/jit/` is mostly new. The random
programs also have pointers a little outside of their bounds, odd lengths, integers in registers that had a
capability, stacks of pointers, and pages that trade places. In half of the tests, the
hart knows the program or part of it from a profile. The first 352 are eleven programs that
no random one is like.

| Run | Result |
|---|---|
| Compiled against interpreted | 560 million steps over 280,000 programs, 910,000 functions compiled, no difference |
| The same, where the browser refuses to compile after a while | no difference over 20,000 programs |
| All of `linux/profile.txt` on CHERI Linux, `--counted`: clang, git, vim, tmux, gdb and others | the same 9,689,467,583 steps and RAM natively, in wasm, and in wasm with a profile |
| Random, stock | 5,146,829 steps over 90,000 tests, no mismatch (seeds from 50000) |
| Single steps against runs, stock | 4 million steps over 20,000 tests, no difference |
| Planted bugs | 41 of 41 caught in compiled code; those in the bounds, the TLB and the blocks again, 10 of 10 |

They found four bugs in code that was never on `main`:

- Bounds came out 1 KiB too low for a small object if the pointer was a little below it, which
  let accesses there through.
- After a jump to a pointer without its tag, a block could run before the trap. That took
  200,000 programs to show.
- An integer kept the bounds of the capability that its register had before.
- A key was stale after the cache of decoded code was emptied.

A fifth was on `main`: the length of a capability that reaches past the end of the address space.
Each has a program of its own now, or a planted bug.

A random program may overwrite its own page tables without a fence. Then both results are
right, so it is left out if they differ. That was 1 of 60,000.

## Functions without a profile, 2026-12-27

Now code that no profile knows is compiled as whole functions too, which is a change of
what goes into one and not of how. One more program of its own has a jump through a table.

| Run | Result |
|---|---|
| Compiled against interpreted | 700 million steps over 350,000 programs, 1.1 million functions compiled, no difference |
| The same, where the browser refuses to compile after a while | no difference over 20,000 programs |
| All of `linux/profile.txt` on CHERI Linux, `--counted` | the same 9,689,467,583 steps and RAM, with and without the profile |
| Planted bugs in compiled code | 42 of 42 caught |

At first, four of the planted bugs went unnoticed, all about pages that change. Functions no longer
had code from two pages in these tests, and a function was only called directly by
another one if both were on a page. They are now, wherever they are, and that is tested by the
same programs.

## Functions compiled ahead, 2026-12-27

Functions can now be made from the bytes of a disk before the guest has them in RAM
([speed.md](speed.md#before-anything-runs)). In the random programs, the disk has what RAM had at
the start, and compiling from it happens before the program or on the way, when the
program may have changed those pages. One more program of its own has a function that goes on on another page, which
trades places with others.

| Run | Result |
|---|---|
| Compiled against interpreted | 700 million steps over 350,000 programs, 1.1 million functions compiled, no difference |
| The same, where the browser refuses to compile after a while | no difference over 20,000 programs |
| All of `linux/profile.txt` on CHERI Linux, `--counted`, with `web/run-linux.mjs --ahead` | the same 9,689,467,583 steps and RAM as natively, with 4,276 functions compiled ahead |
| Planted bugs in compiled code | 45 of 45 caught |

Two of the new planted bugs, a function that does not look at its second page and one
that a fence for that page does not reach, went unnoticed until there was that program. That a page with the same hash is not taken
for another is a unit test, since no random program will have one.

## What was not checked against Sail

- **The PTE capability bits.** They are not in the draft. Unit tests only.
- **Devices**: the CLINT's registers, the PLIC, the serial port and power-off.
  The interrupts themselves were checked.
- **The wasm build** in lockstep. It runs the same programs as the native one
  with the same results.
- **Compiled code**, directly. See above.
- **More than one hart, or RAM shared with other threads.** There is one hart.
- **The jf4j side of the profile.** Nothing here has seen its hardware. The
  purecap build still has S-mode, paging and jarvis's CSRs.

## Where the model and the profile differ on purpose

Stock differs from the draft or the profile in three places:

1. **Compressed hints that leave a register's value alone** (`c.addi rd, 0` and
   the zero shifts). The draft made them NOPs on 2026-11-24. The model still
   traps on them in capability mode, and clears the register's metadata in
   integer mode.
2. **`sc.y` with no reservation, to an address without RAM.** The model reports
   failure in `rd`; `sc.w` in the same model faults. The profile faults for both.
3. **`mstatus.FS` and `VS`.** The model lets them be written without F or V, as
   the privileged manual allows. In the profile they are zero.

The model also has the debug CSR `tselect`, which the hart treats as illegal. The
comparison stops a test that reaches it.

The hart used to treat byte and halfword `lr` and `sc` as illegal too, since Zalrsc
does not define them. It has them since LLVM uses them, and they are compared.
