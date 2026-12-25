# Directories of the host

`--mount` gives the guest a directory of the machine it runs on, to read and write
or only to read. What a program in the guest writes there is in the directory when
the write returns, so it is still there after the machine stops, however it stops.

```sh
target/release/jarvis-run linux --dir target/cheri --mount ~/jarvis-home          # on /mnt
target/release/jarvis-run linux --dir target/cheri --mount ~/src:/src:ro --mount ~/out:/out

```

`--mount DIR[:/PATH][:ro]` is an option of `jarvis-run linux`.
PATH is where the guest has it, `/mnt` if left out. There can be
eight.

## What the guest sees

- **Owners.** Your files are root's in the guest, and everybody else's are
  `nobody`'s (65534). A `chown` to root succeeds and changes nothing, and one to
  anybody else is `EPERM`.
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

That needs `linux/files/linux.patch`. Linux's 9p client gets three things wrong,
which showed up as wrong data here:

1. **A file that is open already is opened again.** It kept its old size and old
   pages. A longer file came out cut short.
2. **A file has grown on the host.** The new part read as zeroes, since a mark for
   "nothing beyond here" never moved.
3. **A file is appended to.** The end of what was cached before stayed, zeroes
   included, for whoever had it mapped. This one needs no host.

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

The device's tag is the path to mount it on, with `:ro` after it if so, and `/init`
mounts every tag that it finds. The machine does not look into the messages: whoever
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

Other file systems of the host that are mounted below the directory are part of it.
