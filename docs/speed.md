# How fast the hart is

`scripts/bench.sh [native|node|firefox]` times programs in the guest, `linux/bench/`, with
the images in `DIR`. On a cloud VM with 4 cores at 2.1 GHz, in seconds (December 26, 2026).
"Before" is a hart that ran one decoded instruction at a time, "blocks" the interpreter as it is
now, and "compiled" what the wasm build did at first. [Further down](#profiles) is what it does
today, with a faster `malloc` in the guest:

| | native | | Node 22 | | | Firefox 162 | | |
|---|---|---|---|---|---|---|---|---|
| | before | blocks | before | blocks | compiled | before | blocks | compiled |
| `cc -O2` of a hello.c, and running it | 1.84 | 1.39 | 2.20 | 1.78 | 1.31 | 2.44 | 1.88 | 1.60 |
| `cc -O2` of 130 lines of C | 5.34 | 3.88 | 6.27 | 4.89 | 4.58 | 6.99 | 5.09 | 4.97 |
| bash: 4,000 times around a loop | 1.66 | 1.15 | 1.92 | 1.51 | 0.97 | 2.16 | 1.55 | 1.17 |
| bash: 60 times `/usr/bin/true` | 0.89 | 0.64 | 1.03 | 0.87 | 0.62 | 1.19 | 0.91 | 0.73 |
| `sha256sum` of 3 MB | 1.48 | 0.78 | 1.97 | 1.16 | 0.48 | 2.03 | 1.17 | 0.59 |
| gawk: a loop with an array | 1.88 | 1.16 | 2.31 | 1.73 | 0.57 | 2.60 | 1.85 | 0.78 |
| seq, sed, grep and sort | 3.21 | 2.25 | 3.76 | 2.90 | 1.61 | 4.22 | 3.07 | 2.34 |
| `mix`: 30 million multiplies and loads | 1.16 | 0.53 | 1.52 | 0.85 | 0.08 | 1.54 | 0.88 | 0.11 |
| `sieve`: primes up to 2 million, 4 times | 1.00 | 0.95 | 1.20 | 1.16 | 0.18 | 1.29 | 1.20 | 0.18 |
| `tree`: a search tree of 30,000 nodes | 0.45 | 0.27 | 0.56 | 0.38 | 0.17 | 0.64 | 0.41 | 0.17 |
| `sort`: `snprintf`, `qsort` and `strcmp` | 1.34 | 0.91 | 1.67 | 1.23 | 0.70 | 1.87 | 1.33 | 0.77 |
| `heap`: 200,000 times `malloc` and `free` | 1.20 | 0.76 | 1.48 | 1.05 | 0.46 | 1.63 | 1.11 | 0.47 |
| `copy`: 150 times `memcpy` of 1 MB | 0.59 | 0.29 | 0.80 | 0.45 | 0.09 | 0.87 | 0.49 | 0.08 |
| `matrix`: soft-float multiplication | 0.79 | 0.43 | 1.04 | 0.61 | 0.09 | 1.08 | 0.66 | 0.12 |

The last two columns of each browser are the mean of two runs, the rest one run. Runs differ
by a few percent, and by more where something gets compiled.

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
and the browser turns that into machine code. `crates/core/src/jit/` does it, and
`crates/wasm` and `web/jarvis.mjs` load the result. The native hart does not: it would take
a generator of machine code of its own.

- **What.** A function of the guest becomes one function of WebAssembly, with up to 2,000
  blocks on up to 64 pages, and calls between them are calls. A jump through a table goes
  straight to the places where it went before. Up to 128 functions go into one module,
  since loading a module takes time of its own.
- **When.** What a [profile](#profiles) knows is compiled almost at once. Other code
  has to show that it is worth it: a block that took 50,000 steps gets compiled, and with it
  the function that it is in, or what comes after it there if the start hardly ran. If it is
  in a small loop, that is compiled alone, with the functions that it calls inlined, one level
  deep, up to 40 blocks.
- **Registers** are locals. In a loop without calls they stay there. Elsewhere, each
  one that is written goes to memory too, so that a call or the interpreter finds it.
- **How far.** Integer arithmetic, loads and stores, jumps, and the RVY instructions that
  compilers use most are inlined. For anything else the function calls the interpreter for
  one instruction, so traps, devices and odd capabilities exist once. Loads and stores through the
  same register have their bounds, permissions and page checked together.
- **Returns.** After a compiled call, the caller compares where the guest went with where the
  call was from. If that is somewhere else, as after `longjmp`, a switch of threads or an
  overwritten stack, the interpreter goes on.
- **The guest cannot tell.** Traps have the same pc, cause and value, steps are counted as
  before, and `--counted` runs are the same as natively. Code that changes, or a page table
  that does, drops the functions concerned, as it does decoded blocks.
- **When not.** Integer mode, which is all that the stock kernel uses, is interpreted. So is
  everything if the browser won't compile any more modules, and with `JIT=0` in Node's
  environment.

Browsers compile a function quickly and badly first, and well only after it ran for a while.
The interpreter is faster than what they make first. So a new function gets a loop around it
that does nothing, 30,000 times, and that makes the browser compile it well at once, on
other threads. Without that, Firefox took 5.0 s in place of 4.0 s for a C file.

### Profiles

Finding out what to compile takes most of the time that a short run of `cc` has. So the images
come with a list: `profile`, 0.3 MB, or 0.2 MB packed. It says for pages of code, by a hash
of what is on them, which blocks run at all, which take most of the time or start a function,
and where jumps through tables go. The hart looks up each page that it decodes, and compiles
what is on the list after a twentieth of the usual steps.

It is a hint and no more. Everything that runs is made from the guest's memory at that
time, with the same checks, so a wrong or missing list makes programs slower and nothing
else. That is also why it is no WebAssembly: compiled ahead of time, clang alone would be
25 MB of it, which a page would have to trust to match the disks, and the browser would still
have to compile it.

`scripts/build-profile.sh`, or `nix build .#cheri-profile`, makes it by running
`linux/profile.txt` in the native hart: C and C++ builds, bash, coreutils, git, vim, tmux,
gdb and others. Add a line there for what should be fast. Programs that you compile in
the guest are not on it, but the libraries and the kernel under them are.

| | Node, before | Node, now | Firefox, before | Firefox, now |
|---|---|---|---|---|
| `cc -O2` of a hello.c, and running it | 1.01 | 0.75 | 1.16 | 0.72 |
| `cc -O2` of 130 lines of C | 3.79 | 3.86 | 4.00 | 3.71 |
| bash: 4,000 times around a loop | 0.72 | 0.49 | 0.88 | 0.51 |
| bash: 60 times `/usr/bin/true` | 0.53 | 0.35 | 0.62 | 0.43 |
| `sha256sum` of 3 MB | 0.49 | 0.42 | 0.66 | 0.45 |
| gawk: a loop with an array | 0.53 | 0.56 | 0.80 | 0.61 |
| seq, sed, grep and sort | 1.14 | 0.83 | 1.71 | 0.92 |
| `mix` | 0.08 | 0.09 | 0.15 | 0.11 |
| `sieve` | 0.17 | 0.21 | 0.19 | 0.20 |
| `tree` | 0.15 | 0.15 | 0.17 | 0.15 |
| `sort` | 0.61 | 0.63 | 0.78 | 0.68 |
| `heap` | 0.06 | 0.07 | 0.08 | 0.07 |
| `copy` | 0.09 | 0.10 | 0.09 | 0.09 |
| `matrix` | 0.09 | 0.11 | 0.12 | 0.10 |

In seconds, from `scripts/bench.sh`, a mean of two runs in Firefox, one in Node 22. "Before" is the hart that knew no
profiles and compiled each block on its own. The benchmark compiles something before it
starts to count, but the second row is still the first big file, so it gains the least. What the very first `cc` takes is
[below](#before-anything-runs). A C file of 60 lines, compiled five times in a row in Firefox, takes 5.2 s and then
3.75 s each, where it took 5.5 and then 5.15.

**What it costs.** There can be 32,000 functions; after that, all are dropped and those that still run come
back. Those five C files make about 30 MB of WebAssembly. The benchmark above takes about 40 MB more
memory in Firefox than before, and 280 MB more in Node. Right after a big program has started, the browser is still busy with
it, and small ones that start then are slower for a second.

Waiting for 50,000 steps is a compromise. At 4,000, a boot with a run of vim was slower than
the interpreter alone, for the reason above. At 200,000, shell loops gain less.

### Programs without a profile

Lua 5.4 stands for programs that you compile yourself. In milliseconds, each part for the
third time in one run, in Firefox, a mean of two runs:

| | blocks | loops | functions |
|---|---|---|---|
| `fib(24)`, recursively | 100 | 85 | 72 |
| `table.sort` of 12,000 numbers | 114 | 98 | 74 |
| formatting and matching strings | 296 | 207 | 176 |
| a table with string keys | 219 | 193 | 160 |
| 60,000 method calls | 109 | 94 | 105 |

"Blocks" is the hart that compiled each hot block and what is around it. "Loops" still did that where
no profile helped, but with better code, and "functions" is how it is now. The first time around, there is
little difference: that is when all of it gets compiled.

`cc` without a profile is a big program that nothing is known about. The C file of 60 lines takes it 4.1 s when
repeated, and took 4.5 s with loops and 5.15 s with blocks. With the profile it is 3.75 s.

### Before anything runs

The first `cc` after a page has loaded used to take three times as long as the next one: clang
is 93 MB that have to come out of the browser's cache, get unpacked and be copied into the
guest, and then the browser has all of its hot code to compile. Now both happen while the
guest waits for someone to type. In seconds, on a page where nothing else ran before, the mean
of three runs in Firefox 162 and one in Chromium 159:

| | Firefox, before | Firefox, now | the next one | Chromium, before | Chromium, now | the next one |
|---|---|---|---|---|---|---|
| `cc -O2` of a hello.c, and running it | 3.1 | 1.2 | 0.9 | 4.3 | 1.0 | 0.6 |
| `cc -O2` of 130 lines of C | 7.4 | 4.2 | 3.9 | | | |

- **Only what has been used.** It takes 30 MB of downloads, half a gigabyte of memory and 12 s
  of processor time, which is a lot for someone who never compiles anything. So the page asks the browser's cache for
  the pieces of the disks, and never the network. Whoever has not run a program
  in this browser, or since its cache was emptied, does without, and their first `cc` is as slow as before.
- **Compiling.** `profile` also says where its pages are on the disks. When the guest has
  had nothing to do for a second, the page reads some of them and compiles the functions there
  that have hot code, 16 at a time, which takes about 10 ms, and then rests for twice as long
  (`web/machine.mjs`, `crates/core/src/jit/ahead.rs`). A key that is pressed meanwhile shows after 5 to
  14 ms, where it is 4 to 8 ms otherwise. Clang's 3,800 functions take 12 s in Firefox and 24 s in Chromium. Whenever the guest
  does something, this waits.
- **Reading.** If the browser has the middle of a disk, the kernel gets `ahead=NAME`, and `/init`
  reads the program there that takes up more than half of the disk, which is clang, two
  seconds after the shell starts and with the lowest priority. It stays in the guest's page
  cache, which gives way to anything that needs the memory.
- **Memory.** Firefox takes 1.1 GB in place of 0.6 GB once all of that is done. After a `cc`, it is
  the same 1.1 GB either way.
- **No trust in the disk.** Those functions are compiled from the disk's bytes, as the page has them, with all
  the checks. The guest may put a program anywhere, change it, or have another version. So
  each page that gets decoded is compared with those that functions were made from: first by the
  profile's hash, which is easy to fake, and then by a fingerprint of 192 bits under a random key that the guest
  does not know, NH from RFC 4418. Two different pages have the same one for one of 2<sup>96</sup> keys. And a function
  is only entered where all of its pages are what they should be.

`?ahead=none` turns this off in the page, and so does `ahead: false` in
[`boot()`](embedding.md#bootoptions).

### What the checks cost

An experiment, not in the code: the same functions of clang, all compiled well by the
browser (Node), with the capability checks left out. A C file took 1.5 s in place of 2.0 s, and 5.5 to
6 s in the interpreter. So the checks are a quarter of that time, and about two fifths of what the
compiled code itself takes. Looking up the page of an address is about 5%.

`docs/sail-check.md` says how all this was checked.
