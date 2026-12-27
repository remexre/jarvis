# Files without a server

The page can give the guest two kinds of files by itself, without a server that has
[directories of the host](host-files.md):

- **`/home` is kept in the browser**, in the private storage that it has for each site.
  This is on by default in jarvis's own page. The shell starts there, in `/home/user`.
- **`/media/NAME` is a folder of your computer** that you pick in the page, to read and
  write or only to read. Only browsers made from Chromium can do that, so in Firefox and
  Safari there is no button for it.

Both are in the "files" menu at the top right.

## /home

It is a whole Linux file system: owners, modes, links, devices and times are all kept,
which the browser's own files do not have. Only extended attributes are missing, and
shared writable mappings, as with directories of the host.

**When it is safe.** What a program writes is in the browser's files by the time that
`write()` returns. So you can close the tab in the middle of something: the files are as
the programs left them. For when the whole computer loses power, `fsync()` counts, and
everything is flushed every five seconds.

**When it is not.** The browser may delete the storage of a site when the disk gets full,
or if you clear the site's data. "Ask the browser to keep it" in the menu rules out the
first: Firefox asks you, Chromium decides alone. Firefox keeps no files in a private window,
and the page says so. Chromium forgets them when it closes. So this is no backup.
"Download as .tar" makes one of everything, with owners, modes and links.

**One tab at a time.** A second tab says that another one has the files, and its `/home`
is not kept. Two guests cannot share a file system that both cache.

**Where it belongs.** To the site, which is the address with its port. The page at
`localhost:8000` does not see the files of the one at `localhost:8001` or `127.0.0.1:8000`.

**How much fits** is up to the browser. Firefox gives a site a tenth of the disk and at
most 10 GiB, `df /home` shows what is left, and programs get `ENOSPC` after that. Files
can still be removed then.

What was in `/home` before it had a directory for each user moves to `/home/user` at the first
start since: [users.md](users.md#what-stays).

`--mount DIR:/home` takes its place, and `?home=none` turns it off.

## /media

Press "Add a folder". It is there at once, no restart needed. The browser remembers it for
next time, and may want you to press "Allow again" then.

What the browser's interface has no words for gets lost:

- **Modes and owners.** Everything is `user`'s and `rwxr-xr-x`. `chmod` succeeds and does
  nothing. Chromium makes new files readable only for you.
- **Links, pipes and devices** cannot be made: `EPERM`.
- **Times** cannot be set. A file has the time when it last changed.
- **Some names.** Chromium refuses `.git`, names that end in a dot, those with one of
  `\ : * ? " < > |`, `.lnk` files and a few more. So **you cannot use a git repository
  there**. `--mount` has no such limits.
- **Directories cannot be moved** in one step. `mv` copies them instead.

And writing works differently. Chromium writes a file anew each time and puts it in place
when it is done, which took 0.3 s for even the smallest one here. So the page saves files
behind the program's back: right after they are closed, every second or so while they stay
open, and before `fsync()` returns. The menu says "saving" until it is done, and the browser
asks before it closes the page. If it is closed anyway, files that were being saved are as
they were before, never half. Because of this a file has to fit in memory to be changed:
1 GiB at most.

The guest sees what you change in the folder meanwhile, as with directories of the host.

## In a page of your own

```js
import { boot, browserFiles, canPickFolders, PickedFolders } from "jarvis";

const home = await browserFiles();                 // on /home. Fails if another tab has it
const folders = await PickedFolders.open();        // on /media
const machine = await boot({ terminal, mounts: [home, folders] });

button.hidden = !canPickFolders();
button.onclick = () => folders.pick({ readOnly: true });  // has to be in answer to a click
```

- `browserFiles({ path, name })`: `name` tells several apart. The object has `usage()`,
  `archive()`, which gives a tar in a `Blob`, `close()` and `remove()`.
  `discardBrowserFiles(name)` removes files that cannot be opened.
- `PickedFolders.open({ path, name })`: has `pick()`, `list()`, `connect(name)` for one that
  has to be allowed again, `forget(name)`, `save()`, `unsaved` and `onChange`.

`boot()` gives the guest neither unless you say so: [embedding.md](embedding.md). Both are
mounts as in `web/jarvis/mount.js`. `web/files-panel.js` is the menu, and
`web/index.html` shows how it is used.

## How it works

```
 guest           machine's worker     page            worker of the files
 -----           ----------------     ----            -------------------
 v9fs      ->    P9 device       ->   request()  ->   web/jarvis/p9.js, 9P2000.L
                                                        web/jarvis/store.js, /home
                                                        web/jarvis/folder.js, /media
```

`web/jarvis/p9.js` is the server for file systems in JavaScript, and answers like `crates/9p`.

**`web/jarvis/store.js`** keeps the whole file system in three files of the browser. Opening one
of those takes Firefox 7 ms, which would be a lot for each file of the guest. `data` has the
contents, in blocks of 4 KiB. The rest is in a log: a snapshot, and after it a frame with a
checksum for each change. When the log gets long, the other of two log files starts with a
new snapshot. Everything but contents is also in memory. Contents are flushed before the log
that speaks of them, and blocks that get free are used again only after that, so a power cut
leaves some earlier state and not a mixture.

Nobody else can change these files, so the guest may keep names and attributes in memory,
which it learns from the `:own` in the mount's tag. That halves what it takes to make a small
file.

If neither log can be read, the page says that the files are damaged and leaves them alone,
until you delete them.

## Speed

On the machine of [host-files.md](host-files.md):

| Firefox 162 | `/home` | `--mount` |
|---|---|---|
| Write 16 MiB, `dd bs=1M` | 0.8 s | 0.9 s |
| Unpack a tar of 244 files of 800 bytes | 5 s | 16 s |

In a picked folder, programs do not wait for the browser to save, so it is about as fast as
`--mount` until they do. Here Chromium could not reach the service that it asks about new
files, which may be part of why each took it 0.3 s.

## What has been checked

- `web/check-store.js`: random changes next to a trivial file system, with ends at any
  moment: the page goes away between two writes or in one, the power goes with any part of
  what was not flushed on the disk, and the storage is full.
- `scripts/check-files.sh store`: the guest's file tests of [host-files.md](host-files.md)
  under Node, and that everything is the same after a restart.
- `scripts/check-files.sh home`, in Firefox 162 and Chromium 159: the same in the page, then
  the archive against GNU tar, a second tab, closing the page while a program writes, a full
  disk (Firefox only, whose limit can be set), deleting everything, and damaged files.
- `scripts/check-files.sh folder`, in Chromium 159: with private storage in place of a folder.
  `node web/check-folder.js --picker` does it with a real folder and the browser's real
  dialogs, and passes too.

Not checked: Safari, other versions, Windows and macOS, private windows, and what happens if
the browser deletes the storage while the page is open.
