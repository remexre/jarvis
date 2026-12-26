# Directories of the host

`--mount` gives the guest a directory of the machine it runs on, to read and write
or only to read. What a program in the guest writes there is in the directory when
the write returns, so it is still there after the machine stops, however it stops.

```sh
target/release/jarvis-run linux --dir target/cheri --mount ~/jarvis-home          # on /mnt
target/release/jarvis-run linux --dir target/cheri --mount ~/src:/src:ro --mount ~/out:/out
node web/serve.mjs --mount ~/jarvis-home                                          # the page
```

With Nix, the page is `nix run . -- --mount ~/jarvis-home`.

`--mount DIR[:/PATH][:ro]` is an option of `jarvis-run linux`, `web/serve.mjs` and
`web/run-js.mjs`. PATH is where the guest has it, `/mnt` if left out. There can be
eight, on different paths.

The page gets these directories from the server that it came from, so one that is served
from somewhere else has none. What a page can do by itself is in
[browser-files.md](browser-files.md).

## What the guest sees

- **Owners.** Your files are [`user`'s](users.md) in the guest, and everybody else's are
  `nobody`'s (65534). What root makes there is `user`'s too: a `chown` to root or to `user`
  succeeds and changes nothing, and one to anybody else is `EPERM`.
- **Permissions** are the host's. The guest's root is you there: it cannot write a
  file that you cannot, whatever `ls` suggests. Your umask counts too.
- **Modes** pass through, but for set-user-id and set-group-id on files, which are
  dropped. A program made in the guest must not become one that runs as you for
  anybody on the host.
- **Symbolic links** are the guest's to follow, in its own file tree. One to
  `/etc/passwd` leads to the guest's, and one that leaves the directory leads
  nowhere. The host never follows them. The guest can make a link that says
  anything, and a program on the host might follow that, as with any directory
  that something else can write to.
- **Pipes and sockets** work between programs of the guest. Devices cannot be made
  or opened.
- **Locks** hold in the guest and not against programs of the host.
- **Not there:** extended attributes, and shared writable mappings of files, which
  fail with `EINVAL`. `lseek()` finds no holes.

## When the host changes files too

The guest keeps what it has read of a file until everybody there has closed it.
What the host writes in the meantime shows

- at once in the names and sizes of files, and to a program that opens the file,
- to a program that has it open as soon as anyone there opens it or looks at its
  size, as `tail -f` does.

That needs `linux/files/linux.patch`. Linux's 9p client gets three things wrong
there, which showed up as wrong data here:

1. **A file that is open already is opened again.** It kept its old size and old
   pages. A longer file came out cut short.
2. **A file has grown on the host.** The new part read as zeroes, since a mark for
   "nothing beyond here" never moved.
3. **A file is appended to.** The end of what was cached before stayed, zeroes
   included, for whoever had it mapped. This one needs no host.

The patch also fixes three things that have nothing to do with the host:

- **A write that fails halfway**, as on a full disk, was issued twice, which freed memory
  that was in use, and at the wrong place in the file. It now returns what was written.
- **Large writes** went out in messages of 4 KiB, whatever `msize` says. They are up to
  128 KiB now, and `dd` five times as fast.
- **The time of a file that was written to**, where attributes are cached
  ([browser-files.md](browser-files.md)), was the guest's idea of it and not the server's.

The stock kernel has no patches, so there `/init` mounts with `cache=none`: slower,
and right except in mappings.

`p9cache=MODE` among the kernel arguments (`--append`) picks another of 9p's
[modes][9p]. Keep `loose` for directories that nobody else changes: it was seen to
write over what the host had appended. `mmap` allows shared writable mappings, but
it got sizes wrong within a few steps of `filetest`, and it holds back writes, so
closing the page loses them.

[9p]: https://docs.kernel.org/filesystems/9p.html

## How it works

```
 guest                      machine                 host
 -----                      -------                 ----
 v9fs, 9pnet_virtio   ->    crates/core/src/p9.rs   crates/9p, one per mount
   9P2000.L messages        a virtio device that    in jarvis-run itself, or behind
   in a virtio queue   <-   passes them along       the page's server
```

The device's tag is the path to mount it on, with `:ro` after it if so, or `:own` if only
the guest changes what is there, and `/init` mounts every tag that it finds. The machine does not look into the messages: whoever
runs it takes them with `Board::p9_request` and answers with `Board::p9_complete`, in
any order.

`crates/9p` is the server, for Linux hosts. It has to keep a guest that might be up to
anything inside one directory:

- Everything that the guest knows of is a handle here that is held open (`O_PATH`).
  The only way from one to the next is a single name. `..` and names with a `/` are
  refused, and a symbolic link is a thing in itself and never a way.
- Each step is relative to the handle, through `/proc/self/fd`. So it does not matter
  if somebody moves a directory or puts a link in its place meanwhile.
- `:ro` is enforced here, in one place, before anything else is looked at. The guest
  also mounts it read-only, but nothing rests on that.
- Only plain files and directories are ever opened, so not a device or a pipe that
  is in the directory.

### The page

A mount is an object with a `tag` and `request(message)`, a function that returns a
promise of the answer (`web/mount.mjs`). `new Machine({ mounts })` takes a list, so a
page can bring a file system of its own. The server has to act on messages in the
order that they come.

The ones that `web/serve.mjs` offers go over a WebSocket each, with a
`jarvis-run 9p` at the other end that serves the directory. When the socket goes, so
does the server, and the guest gets I/O errors. A reload starts afresh.

A server on this computer can be reached by every page in the browser, and by every
program here. So `web/serve.mjs`

- offers nothing unless `--mount` says so, and listens on 127.0.0.1 only,
- refuses pages of other sites, by `Origin`, and those of a name that has been made
  to lead here, by `Host`,
- refuses programs of other users, by the owner of the connection in `/proc/net/tcp`.

The page itself has all that the guest has, and so does a JavaScript process
([js-processes.md](js-processes.md)), which runs with the page's powers. What is
mounted `:ro` is read-only for them too.

Other file systems of the host that are mounted below the directory are part of it.

## Speed

On a shared cloud machine with four cores, where the times move by a third from one
run to the next:

| | native | Firefox 162 |
|---|---|---|
| Write 16 MiB, `dd bs=1M` | 0.3 s | 0.9 s |
| Unpack a tar of 244 files of 800 bytes | 2.8 s | 16 s |

So a small file takes about 11 ms natively and 60 ms in the page. That is 48 messages for
each, one after the other: Linux asks for names and attributes again at every step, since
the host may have changed them. Keeping them for a second would save more than half, at
the price of seeing the host's changes that much later. Nobody has built that. What
[the browser keeps](browser-files.md) needs no such care, and is three times as fast.

## What has been checked

`scripts/check-files.sh [node|firefox]` runs `linux/files/check.sh` in the guest and
compares both sides afterwards. `web/check-serve.mjs` is about who the page's server
refuses. `nix build .#checks` has both. By hand, on scratch directories:

- 60 runs of 400 random system calls gave the same results on the mount as on tmpfs,
  but for holes and the end of a directory in `lseek()`.
- `filetest`, which reads, writes, appends, truncates and maps one file through five
  descriptors in two processes, 8 runs of 1,500 steps.
- `jarvis-run` was killed with `SIGKILL` while the guest wrote lines. Everything that
  the guest had said was written was in the file. That is about the machine stopping.
  When the host itself loses power, `fsync()` counts, which reaches the host's.

Not checked: browsers other than Firefox 162, hosts that are not x86-64 Linux, and
file systems on the host other than ext4.
