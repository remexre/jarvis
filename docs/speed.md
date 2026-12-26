# How fast the hart is

`scripts/bench.sh [native|node|firefox]` times programs in the guest, `linux/bench/`, with
the images in `DIR`. On a cloud VM with 4 cores at 2.1 GHz, in seconds, before and after
the hart ran blocks (December 26, 2026):

| | native | | Node 22 | | Firefox 162 | |
|---|---|---|---|---|---|---|
| | before | after | before | after | before | after |
| `cc -O2` of a hello.c, and running it | 1.84 | 1.39 | 2.20 | 1.85 | 2.44 | 1.89 |
| `cc -O2` of 130 lines of C | 5.34 | 3.88 | 6.27 | 5.21 | 6.99 | 5.09 |
| bash: 4,000 times around a loop | 1.66 | 1.15 | 1.92 | 1.56 | 2.16 | 1.58 |
| bash: 60 times `/usr/bin/true` | 0.89 | 0.64 | 1.03 | 0.89 | 1.19 | 0.93 |
| `sha256sum` of 3 MB | 1.48 | 0.78 | 1.97 | 1.11 | 2.03 | 1.18 |
| gawk: a loop with an array | 1.88 | 1.16 | 2.31 | 1.71 | 2.60 | 1.77 |
| seq, sed, grep and sort | 3.21 | 2.25 | 3.76 | 2.99 | 4.22 | 3.10 |
| `mix`: 30 million multiplies and loads | 1.16 | 0.53 | 1.52 | 0.92 | 1.54 | 0.90 |
| `sieve`: primes up to 2 million, 4 times | 1.00 | 0.95 | 1.20 | 1.19 | 1.29 | 1.21 |
| `tree`: a search tree of 30,000 nodes | 0.45 | 0.27 | 0.56 | 0.38 | 0.64 | 0.39 |
| `sort`: `snprintf`, `qsort` and `strcmp` | 1.34 | 0.91 | 1.67 | 1.26 | 1.87 | 1.35 |
| `heap`: 200,000 times `malloc` and `free` | 1.20 | 0.76 | 1.48 | 1.04 | 1.63 | 1.12 |
| `copy`: 150 times `memcpy` of 1 MB | 0.59 | 0.29 | 0.80 | 0.45 | 0.87 | 0.48 |
| `matrix`: soft-float multiplication | 0.79 | 0.43 | 1.04 | 0.59 | 1.08 | 0.66 |

Each is one run, and runs differ by a few percent. `sieve` spends its time waiting for
memory.

## Blocks

`crates/core/src/decode.rs` decodes the instructions from one jump to the next, on one page,
into a block of 8 bytes each. `Cpu::run_blocks` checks once for a block what used to be
checked for every instruction: that pc is inside the bounds and on a page that may run, and
how many steps are left. Nothing about that shows in the guest. A run that ends in the
middle of a block does the part that it has steps for, and a trap in the middle works out
its pc from the lengths of the instructions before it.

- **From block to block.** A block knows the blocks that its branches lead to on the same
  page. Every other jump is looked up by its target, in a table of the last 4,096. SFENCE.VMA
  empties that, as does anything that drops decoded code.
- **Loads and stores.** The TLB has only pages of RAM, and gives an offset in it. A
  misaligned address matches no entry. Neither does a store to a page with decoded code. So
  one comparison covers all of these, and whatever fails it goes the long way.
- **Capabilities.** Each register has the decoded bounds and permissions of the last
  capability that something was accessed through (`Reach`). If the metadata is the same and
  the address is inside those bounds, they still hold.
- **Tags** take a byte each, so that a store need not read what it changes. That is 32 MB
  for 256 MiB of RAM, where it was 4 MB. Browsers only back what is touched.

A CSR instruction, a fence for the TLB, a trap or an interrupt still takes the long way each
time, about as before.

## Compiled code

The wasm build turns code of the guest that ran a lot into WebAssembly while the guest runs,
and the browser turns that into machine code. `crates/core/src/jit.rs` does it, and
`crates/wasm` and `web/jarvis.mjs` load the result. The native hart does not: it would take
a generator of machine code of its own.

- **What.** A block that took 50,000 steps gets compiled along with the blocks around it that
  ran too: branches, loops and calls, one level deep, up to 40 blocks on up to 8 pages. That
  is one WebAssembly function in a module of its own. Registers, and the bounds of the
  capabilities in them, are its locals for as long as it loops.
- **How far.** Integer arithmetic, loads and stores, jumps, and the RVY instructions that
  compilers use most are inlined. For anything else the function calls the interpreter for
  one instruction, so traps, devices and odd capabilities exist once. Loads and stores through the
  same register have their bounds, permissions and page checked together.
- **The guest cannot tell.** Traps have the same pc, cause and value, steps are counted as
  before, and `--counted` runs are the same as natively. Code that changes, or a page table
  that does, drops the functions concerned, as it does decoded blocks.
- **When not.** Integer mode, which is all that the stock kernel uses, is interpreted. So is
  everything if the browser won't compile any more modules, and with `JIT=0` in Node's
  environment.

**What it costs.** Compiling pays off after a while, so a program that runs for a second,
with its time all over the place, gains little: that is `cc`. There can be 4,000 functions;
after that, new ones take the place of old ones. The whole benchmark compiles about 3,300,
and took MEMORY.

Waiting for 50,000 steps is a compromise. At 4,000, a boot with a run of vim was slower than
the interpreter alone, since browsers first compile quickly and badly. At 200,000, shell
loops gain nothing.

`docs/sail-check.md` says how all this was checked.
