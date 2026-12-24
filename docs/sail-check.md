# Checking the hart against the Sail model

`crates/cosim` runs the Rust hart and the Sail model side by side. After every
step it compares the whole architectural state: 31 registers with metadata and
tags, `pcc`, the privilege mode, every CSR the profile has, the timer and the
LR/SC reservation. Memory and its tags are compared at the end of each test.

**Reference**: `CHERI-Alliance/sail-riscv` at
`f76bb1985d22a779e1131002617d06ddb9cbee3b`, built with Sail 0.19.1 and configured
by `crates/cosim/sail/rv32y.json`. This is the model behind the draft, but not
the same thing as the draft: see the differences below.

Two builds are used:

- **stock**: the model as published. It always includes Zylg, which the profile
  leaves out, so the hart runs with Zylg on.
- **profile**: the model with `no-zylg.patch`, which removes Zylg. The hart then
  uses the profile's own capability encoding. The patch is this project's
  reading of the draft, so agreement here is weaker evidence than with stock.

Both runs set the hart's `sail_compat` switch, described below.

## Results, 2026-12-24

| Run | Result |
|---|---|
| Random, stock | 4,595,455 steps over 80,000 tests, no mismatch (seeds from 100000000 and 200000000) |
| Random, profile | 4,638,728 steps over 80,000 tests, no mismatch (seeds from 150000000 and 250000000) |
| Reset state, both builds | agrees, setting aside the pc and `mtimecmp` |
| riscv-tests rv32 `ui um ua uc mi si`, `p` variants, stock | 72 of 73 pass in lockstep |
| riscv-tests rv32 `ui um ua uc`, `v` variants, profile | 58 of 58 pass in lockstep |
| `guest/purecap.S`, profile | agrees for 300,000 steps |

The odd one out is `rv32mi-p-breakpoint`. It needs the debug trigger CSRs, which
the profile does not have. It also fails outside lockstep, natively and in wasm,
where the other 130 programs pass.

A random test is a random starting state, 64 KiB of random memory and up to 100
steps. The generator leans towards states that get past the first check. About
66% of all steps retired an instruction; the rest trapped or took an
interrupt. Tests vary between running with the hart's TLB and without.

**Would it notice a bug?** `scripts/mutants.py` plants 21 bugs in the hart, one
at a time. The random tests catch all 21 within 20,000 tests. Earlier
versions of the generator missed several, which is why it is shaped the way it is.
That run used the stock build only. These are bugs someone thought of; it says little about the others.

## What was not checked against Sail

- **The profile's exact configuration.** `sail_compat` was on. With it off, the
  hart differs in the three ways listed below, and only unit tests cover those.
- **The PTE capability bits.** They are not in the draft. Unit tests only.
- **A hart without Zyhybrid**, which is what a purecap-only jf4j would be. The
  model always has it. One unit test.
- **Devices**: the CLINT's registers, the console and power-off. Timer and
  software interrupts themselves were checked.
- **The wasm build** in lockstep. It runs the same programs as the native one
  with the same results.
- **More than one hart, or RAM shared with other threads.** There is one hart.
- **The jf4j side of the profile.** Nothing here has seen its hardware.

## Where the model and the profile differ on purpose

`sail_compat` makes the hart follow the model on these:

1. **Compressed hints that leave a register's value alone** (`c.addi rd, 0` and
   the zero shifts). The draft made them NOPs on 2026-11-24. The model still
   traps on them in capability mode, and clears the register's metadata in
   integer mode.
2. **`sc.y` with no reservation, to an address without RAM.** The model reports
   failure in `rd`; `sc.w` in the same model faults. The profile faults for both.
3. **`mstatus.FS` and `VS`.** The model lets them be written without F or V, as
   the privileged manual allows. In the profile they are zero.

The model also accepts byte and halfword `lr` and `sc`, which Zalrsc does not
define, and has the debug CSR `tselect`. The hart treats all of these as illegal.
The comparison stops a test that reaches one; 6 of the 160,000 did.
