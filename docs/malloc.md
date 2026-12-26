# malloc in the guest

Programs in the guest get their memory from an allocator of our own, `capslab`, in
`src/malloc/capslab` of the patched musl (`linux/cheri/musl.patch`). musl's, mallocng, is
made for little memory and for finding misuse, not for speed, and the CHERI port adds a hash
table to it. `malloc()` and `free()` of 32 bytes took about 1,260 instructions between
them. Now they take 95.

`--with-malloc=mallocng` for musl's `configure` brings the other one back.

## How it works

- **Slabs.** Up to 4096 bytes, a block is a slot in a slab of 1 to 8 pages, and all slots of
  a slab have one size, out of 28. Up to 128 KiB, it is a run of pages. Above that, it is a
  mapping of its own.
- **A map from pages to slabs.** What a program passes to `free()` is bounded to the block,
  so the allocator has to find its own pointer to that memory. With 32-bit addresses,
  a table with an entry for each page will do: 8 MiB of addresses, and one page of memory
  for each 2 MiB of heap.
- **A word for each slot**, kept away from the blocks. While a slot is in use, the word is the
  upper half of the pointer that `malloc()` returned, which is its bounds and permissions.
  `free()` compares it to what it gets. When the slot is free, the word links it in a queue, and
  has bits set that no valid capability has.
- **First in, first out.** A slot that was freed is used again after all others that were
  free in its slab.
- **Free pages** are joined with their neighbors and kept for later. A process keeps up to 1 MiB
  that way, or a quarter of what it has in use. Past that, they go back to the kernel.

One lock serves all threads, and is not touched while there is only one.

## What it promises

`linux/cheri/malloctest.c` checks these in the guest. mallocng passes them too, but for the
last two.

- `malloc(10)` returns a pointer to 10 bytes, and writing the 11th faults. Every length
  up to 512 is exact. For more, it is the next that a capability can express, at most 1/64 more.
- The pointer cannot run code in the block, nor unmap it.
- `free()` and `realloc()` take only what `malloc()` returned: the same address, bounds and
  permissions, and the tag. A second `free()`, a pointer into the middle, one with
  other bounds and one to anything else crash the program.
- No pointer of the allocator's own is ever in a block.
- `fork()` is safe while other threads allocate. With mallocng the child could wait forever,
  for a lock of its hash table.
- What was freed goes back to the kernel. mallocng's hash table stayed as large as it had been.

As before, nothing stops a program that uses a block after freeing it, until the slot is given
out again and after ([cheri-linux.md](cheri-linux.md), "Revocation"). Three things differ:

- mallocng unmaps a group of slots as soon as the last is free, so using a freed block
  often faults. Here that is so only above 128 KiB. Below, the pages stay, and the program reads
  old data, or zeros.
- mallocng puts blocks at varying offsets in their slots. Here an address comes back once
  the queue has gone round. A second `free()` of a block that has since been given out
  again, with the same length, goes unnoticed in both.
- mallocng kept a few bytes next to each block, and looked at them for damage. There are none
  now, and nothing can reach past its bounds to do any.

## How fast it is

Before and after, on the same hart, that of `b4e3133`. Instructions are the guest's, with the
kernel's, and repeat from run to run. Seconds do not, by 10% or so, on a cloud VM with 4 cores.
Programs are from the disks. The last five are `malloctest NAME`, with 100,000 calls of `malloc()`
in the first two.

| | Instructions, millions | Native, s | Firefox 162, s |
|---|---|---|---|
| bash, `((i++))` 20,000 times; instructions for 3,000 | 78 → 47 | 6.1 → 3.8 | 9.1 → 4.8 |
| bash, 200 of `$(echo $i)` | | 1.7 → 1.1 | 2.9 → 2.0 |
| `cc -O2` of `hello.c`, and linking | 156 → 131 | 1.6 → 1.2 | 2.4 → 1.7 |
| `cc -O0 -c` of Lua's `lcode.c`, 1,900 lines | 662 → 577 | 6.7 → 6.6 | 10.6 → 9.4 |
| the same with `-O2` | 1,797 → 1,580 | 21.1 → 18.1 | 29.1 → 25.3 |
| `c++ -O1` with `<iostream>` | 2,204 → 2,028 | 27.5 → 25.5 | 39.5 → 34.9 |
| `make` that runs `mkdir` and `cp` for 100 files | | 3.7 → 2.4 | 4.6 → 3.7 |
| `make -n`, ten times | 173 → 131 | | |
| `git init`, `add`, `commit`, `log` with 40 files | 57 → 42 | | |
| vim, a script that replaces and saves | 97 → 72 | | |
| `sed`, `sort` and `uniq` of 20,000 lines | 141 → 127 | | |
| `pairs`: one block of 32 bytes at a time | 128 → 11 | 1.2 → 0.09 | 1.7 → 0.17 |
| `mixed`: up to 3000 bytes, 4096 blocks at once | 103 → 36 | 0.9 → 0.3 | 1.4 → 0.6 |
| `tree`: 98,000 blocks of 24 bytes | 65 → 17 | 0.5 → 0.1 | 0.8 → 0.2 |
| `realloc`: buffers that grow to 60 KB | 78 → 10 | 0.8 → 0.06 | 1.2 → 0.13 |
| `pages`: 10,000 buffers of 5 to 100 KB | 240 → 9.8 | 2.6 → 0.09 | 4.0 → 0.17 |

bash spent about half of its time in `malloc()` and `free()`. clang spent 8 to 10%, and that is
all that can be had there.

Memory is the same or less for all of these, within 8%, but for `pages`, where the
1 MiB that a process may keep shows: 0.4 MB before, 1.6 MB after. clang's most is 69.2 MB for
`lcode.c`, and was 70.3.

## What else there was

- **mallocng without the hash table**, and without bounds, which is the most that work on it could
  have given, still takes 1,100 instructions for `pairs`.
- **snmalloc and jemalloc** have been made to work with CHERI, on 64-bit machines, and
  [snmalloc did best][picking] of those that were compared on Morello, for speed and against
  misuse. We did not try them here. snmalloc works in chunks of 16 KiB, for programs with many
  threads and much memory, and a guest where each `ls` is a process wants little of either.

[picking]: https://arxiv.org/abs/2303.15130
