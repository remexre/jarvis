# jarvis in a project of your own

`web/jarvis/` is a library for pages and for Node: it boots machines, runs programs in them, and
gives those programs things of the page's. It comes with types, and with no dependencies.

- [In another project](#in-another-project): how to get at it
- [Running programs](#running-programs), with their output and exit status, from outside
- [More terminals](#more-terminals), each with a shell or another program of its own
- [Many machines](#many-machines), for environments and evals
- [`boot(options)`](#bootoptions) and all that a machine can do
- [What a page needs](#what-a-page-needs)
- [Offering things to the guest](#offering-things-to-the-guest): files and commands under `/page`

## In another project

With Nix, a project takes jarvis as an input and puts the package `jarvis-js` where TypeScript,
Node and editors look for packages:

```nix
inputs.jarvis.url = "github:remexre/jarvis";
# ...
devShells.${system}.default = pkgs.mkShell {
  packages = [ pkgs.nodejs pkgs.typescript ];
  JARVIS_IMAGES = jarvis.packages.${system}.cheri-images;
  shellHook = "mkdir -p node_modules && ln -sfn ${jarvis.packages.${system}.jarvis-js} node_modules/jarvis";
};
```

```ts
import { boot } from "jarvis";

const machine = await boot({ images: process.env.JARVIS_IMAGES });
const { code, stdout } = await machine.exec("uname -a");
machine.terminate();
```

[`examples/env`](../examples/env) is a whole project like that, which has a program of its own in
the guest too and works in a page as under Node. Copy it to begin another. It is also one of the
checks here, so what it does keeps working.

| Import | |
|---|---|
| `jarvis` | all that this page describes, for pages and for Node, and the types |
| `jarvis/term.js` | [the terminal](terminal.md), for pages |
| `jarvis/node.js` | `hostDirectories("DIR:/PATH:ro")` and `keptHome("DIR")` for `mounts`: directories of this computer ([host-files.md](host-files.md)), and a `/home` that lasts ([browser-files.md](browser-files.md)). The first needs `jarvis-run` on `PATH` or in `$JARVIS_RUN` |

**Images** are what a machine boots from: `cheri-images`, or a set with the programs that you want,
from [packages.md](packages.md). `images` is their directory, for Node a path or a `file:` URL.

**In npm's projects** where `npm install` empties `node_modules`, make the link `.jarvis` instead,
and have `"jarvis": "file:.jarvis"` in `package.json`.

**In a page,** jarvis starts workers and loads wasm, which it finds beside its own files. The
simplest way is to serve the package as it is, and to leave it out of what a bundler puts together:

```html
<script type="importmap">{ "imports": { "jarvis": "./jarvis/index.js", "jarvis/": "./jarvis/" } }</script>
```

With `esbuild --external:jarvis '--external:jarvis/*'`, or no bundler at all, that is everything.

Vite can also take it in. It needs this, and the images where the page asks for them:

```js
const headers = { "Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp" };
export default {
  build: { target: "esnext" },
  worker: { format: "es" },
  optimizeDeps: { exclude: ["jarvis"] },
  server: { headers, fs: { allow: [".", "/nix/store"] } },
  preview: { headers },
};
```

It misses the terminal's files, so copy `terminal/` out of the package into `public/`, and say
`Terminal.create(element, { assets: new URL("/terminal/", location.href) })`.

**Node** has to be 22.3 or later.

## Running programs

```js
const r = await machine.exec("make -j2 test 2>&1 | tail", { cwd: "/home/user/src", timeout: 60_000 });
if (r.code !== 0) console.log(r.stdout, r.timedOut);
```

| `Machine` | |
|---|---|
| `exec(command, options)` | runs a program to its end, and resolves to `{ code, signal, stdout, stderr, timedOut, truncated }`. That it failed is no error |
| `spawn(command, options)` | starts one to talk to: `stdin.write()` and `stdin.end()`, `stdout` and `stderr` to iterate over, `kill(signal)`, and `exited`, a promise of `{ code, signal }` |
| `writeFile(path, data, { user, mode })` | makes a file, and the directories on the way to it. It is `user`'s if nothing else is said |
| `readFile(path)` | its bytes. Root reads it, so this works for every file |
| `ready` | a promise that resolves when the guest can run programs. All of these wait for that by themselves |

A command that is a string goes to the user's shell, bash, as `bash -c` has it. An array is a
program and its arguments, and no shell sees those.

| Option | |
|---|---|
| `cwd`, `env` | the directory, the user's home if left out, and more variables |
| `user` | `"user"` if left out, who [becomes root with doas](users.md), or `"root"`, or any other |
| `input` | text or bytes for its standard input, of any size. Without it, there is nothing to read |
| `timeout` | milliseconds until it is killed, with all that it started |
| `signal` | an `AbortSignal` that does the same. `exec()` then fails with its reason |
| `maxOutput` | how many bytes to keep of each stream, 16 MiB if left out. The rest is thrown away, and `truncated` is true |

`exec()` fails if there is no such program, directory or user, or if the machine stops. The last
four options are only `exec()`'s.

- **There is no terminal.** For programs that want one, such as vim, see
  [below](#more-terminals).
- **It ends when the program does.** What the program left in the background goes on, and its
  output from then on is lost. A timeout ends that too, unless it has made a session of its own.
- **Up to 48 run at once,** with those in terminals. More wait for their turn.
- **They are at the same machine** as whoever sits at the console: the same files, processes and
  memory.

This is `/bin/pageexec` (`linux/js/pageexec.c`), which `/init` starts as root, and
`web/jarvis/exec.js`. They talk over [`/page`](#how-it-works), so it needs no network, no console
and no change to the disks. In the guest, only root can see it.

## More terminals

The console is one terminal, and a machine can have as many others as you like, or only others:

```js
const left = await Terminal.create(document.querySelector("#left"));
const right = await Terminal.create(document.querySelector("#right"));
const machine = await boot({ images });
await machine.openTerminal(left);
const vim = await machine.openTerminal(right, { command: "vim notes.txt", cwd: "/home/user" });
await vim.exited;
```

`openTerminal(terminal, options)` starts a program in a terminal device of its own, and resolves
when it runs. The program has the terminal's size and hears when that changes, ^C and job control
work, and what happens in one terminal is nothing to the others. When its program ends, the
terminal keeps what it shows, and may be given to `openTerminal()` again.

[`examples/terminals`](../examples/terminals/index.html) is a page that opens and closes them:
`nix run .#terminals`.

| Option | |
|---|---|
| `command` | a string for the shell or an array, as for `exec()`. If left out, a login shell, with the environment that the console's has |
| `cwd`, `env`, `user` | as for `exec()`. `TERM` is the console's, so `env` has to say if the terminal is not like xterm |

| What it resolves to | |
|---|---|
| `exited` | a promise of `{ code, signal }`, once the program has ended and the terminal has all that it wrote. It fails if the machine stops |
| `close()` | hangs up, as closing a terminal's window does. The program gets SIGHUP, which ends a shell and what runs in it. A program that goes on after that still counts as one of the 48. Do this before `terminal.dispose()` |
| `type(data)` | types something, and resolves when the guest has taken it |
| `resize({ cols, rows })`, `kill(signal)` | for a terminal that does not say its size by itself, and a signal |

**The terminal** is the same as for `boot()`: the one of `term.js`, or any object with
`write(bytes)`, and with `onData(f)`, `size` and `onResize(f)` as far as it has them. So a program
can be at a terminal that nobody sees, under Node too, for an environment that offers one:

```js
let screen = "";
const decoder = new TextDecoder();
const size = { cols: 100, rows: 30 };
const write = (bytes) => void (screen += decoder.decode(bytes, { stream: true }));
const gdb = await machine.openTerminal({ size, write }, { command: ["gdb", "-q", "./a.out"] });
await gdb.type("break main\r");
```

That gets all that the program sends, escape sequences too. To know how the screen looks, pass the
bytes on to a terminal emulator, such as `@xterm/headless`.

[`examples/playground`](../examples/playground/index.html) does it for a program's output, which
then comes as it is printed, and lets gdb say where the program faulted: `nix run .#playground`.

**If `write()` returns a promise,** the next bytes come when that resolves. A program that is more
than about 128 KiB ahead of its terminal waits, and ^C reaches it all the same.

## Many machines

```js
const images = await loadImages(dir);
const machines = await Promise.all(tasks.map(() => boot({ images })));
```

`loadImages()` reads them once for all, and a machine changes none of it: what the guest writes to
its disks is in its memory. **To start over, `terminate()` the machine and boot another.** Nothing
of the first is left, whatever it did.

On one shared 4-core cloud machine, under Node 22, with the default 256 MiB of RAM:

| | |
|---|---|
| From `boot()` to the end of a first `exec("true")` | 1.5 s, or 2.9 s for each of 4 at once |
| `exec(["true"])`, and `exec("true")`, which starts bash | 10 ms and 30 ms |
| Memory for each, when it has just booted | about 160 MB. It grows with what the guest uses, up to its RAM and that |
| A machine with nothing to do | about 1% of a processor |

What they do not have, and an environment may want:

- **Snapshots.** A machine cannot be saved, copied or put back to how it was a moment ago.
- **The same run twice.** The clock is this computer's, and the guest's random numbers are random.
  `jarvis-run linux --counted` is a machine that repeats to the bit, but without any of this.
- **A network.** That makes it hard to get out, but also to get things in: use `writeFile()`,
  `mounts` or [packages](packages.md).
- **A boundary that somebody has tested against attacks.** The guest is a program in wasm, in a
  worker, with only what the options give it. But [JavaScript processes](js-processes.md) are
  workers with all that the page has, or under Node all that you have on this computer. **If you do
  not trust what runs in the guest, say `jsProcesses: false`,** and starting one fails.

## `boot(options)`

Loads the images, boots, and resolves to a `Machine` when it starts to run. The first
prompt comes a second or two later. It fails if a file is missing or a page is not
cross-origin isolated.

| Option | |
|---|---|
| `images` | the directory, relative to the page, or what `loadImages()` returned. `"images"` if left out |
| `wasm` | the hart, if `jarvis_wasm.wasm` is not beside the library's other files: its address, or a `WebAssembly.Module` |
| `terminal` | for the console, [Ghostty](terminal.md): `await Terminal.create(element)` from `jarvis/term.js`. Or any object with `write(bytes)` and `onData(f)`, where `f` takes text or bytes, such as one from xterm.js. If it has `size` and `onResize(f)` too, the guest follows its size. Leave it out for a machine without a console to look at. When the console's shell ends, the machine powers off, which is not so for [other terminals](#more-terminals) |
| `page` | what to offer: an object of names and things |
| `ramMiB`, `args` | 256, and more kernel arguments, such as `"quiet"` |
| `disks` | read-only disks, if not those in `images/disks`. See `web/jarvis/disk.js` |
| `ahead` | `false` if programs that were used in this browser before are not to be compiled and read while the guest is idle. That takes half a gigabyte of memory if clang is one of them: [speed.md](speed.md#before-anything-runs) |
| `mounts` | file systems: files that the browser keeps, folders that the user picks, [browser-files.md](browser-files.md), or directories of a server's computer, [host-files.md](host-files.md). None if left out |
| `jsProcesses` | `false` for a guest without [JavaScript processes](js-processes.md), which can do whatever the page or Node can |
| `onConsole(bytes)` | console output, whether or not there is a terminal |
| `onStop(why)` | the same as `stopped`, below |
| `onPageError(error, path)` | an error in a function of a file. It goes to `console.error` if left out |

| `Machine` | |
|---|---|
| `exec()`, `spawn()`, `readFile()`, `writeFile()`, `ready` | [above](#running-programs) |
| `openTerminal()` | [above](#more-terminals) |
| `expose(path, thing)` | offers something more, in place of what was at that path. Returns a function that takes it back |
| `expose({ name: thing })` | the same for several |
| `withdraw(path)` | takes back a file or a whole directory |
| `compiled` | a promise that resolves when nothing is left to compile while the guest is idle, to the number of functions |
| `type(text)`, `resize({ cols, rows })` | types at the console, and says how large it is. `boot()` does both for the terminal |
| `stop()` | pulls the plug. `poweroff` in the guest is the orderly way |
| `terminate()` | the same, also if the machine no longer answers |
| `stopped` | a promise of `{ code }` after a power-off, or `{ error }` |

## What a page needs

Everything in one directory, for any web server, is what `scripts/build-static.mjs` or
`nix build .#jarvis-static` makes: [static-hosting.md](static-hosting.md). By hand, it is

- **The library:** the package `jarvis-js`, or `web/jarvis/` with `jarvis_wasm.wasm` in it and, if
  you use `term.js`, `terminal/` from `scripts/build-terminal.sh`. It has to be on the page's own
  origin, because browsers start workers from nowhere else.
- **The images,** in one directory: `fw_dynamic.bin`, `Image`, `rootfs.cpio`, and `disks/` if there
  are any. With `profile`, programs on those disks are fast sooner
  ([speed.md](speed.md#profiles)). All of these but the disks, and the wasm, may be packed with
  zstd, without another name.
- **Two headers** on the page and on the library's files, for shared memory:

  ```
  Cross-Origin-Opener-Policy: same-origin
  Cross-Origin-Embedder-Policy: require-corp
  ```

  Where the host cannot send them, call `isolate()` first, and a service worker adds them:
  [static-hosting.md](static-hosting.md#in-a-page-of-your-own). `boot()` never does that by
  itself.

  They have side effects. Images, scripts and frames from other origins load only if
  those agree, by CORS or a `Cross-Origin-Resource-Policy` header. The page also loses
  `window.opener`. A page in a frame needs the headers on every page around it.

## Offering things to the guest

A page can offer the machine things: a heading, a stream of clicks, a function.
They appear under `/page` in the guest, as files and commands, so that a shell, a C
program and a [JavaScript process](js-processes.md) all use them the same way. A program
under Node can do the same.

```html
<h1 id="title">Hello</h1>
<div id="screen" style="height: 30em"></div>
<script type="module">
  import { boot, value, events } from "jarvis";
  import { Terminal } from "jarvis/term.js";

  const machine = await boot({
    images: "images",
    terminal: await Terminal.create(document.querySelector("#screen")), // or none
    page: {
      title: value({ get: () => title.textContent, set: (s) => { title.textContent = s; } }),
      clicks: events(document, "click", (e) => `${e.clientX} ${e.clientY}`),
      bin: {
        highlight(selector) {
          const found = document.querySelectorAll(selector);
          found.forEach((e) => e.classList.add("highlight"));
          return `${found.length} found`;
        },
      },
    },
  });
</script>
```

```sh
~ $ cat /page/title
Hello
~ $ date > /page/title
~ $ highlight 'a[href^=http]'
12 found
~ $ while read x y; do echo "$x across"; done < /page/clicks
```

[`examples/demo`](../examples/demo/index.html) is a page like that: `nix run .#demo`.

Programs see what the page offers and nothing else of it. **That is not a security
boundary.** It is a matter of tidiness: a JavaScript process is a worker of the page's
own origin, and can `fetch` whatever the page can. Do not run programs that you would
not run as a script of the page.

A page that shows and hides parts of itself can offer what belongs to each part while it
is there: `const undo = machine.expose("bin/zoom", zoom)`. A command that is started after
`expose()` returns finds it.

## What to offer

| Thing | In the guest |
|---|---|
| `{ ... }` | a directory. Commands in `/page/bin` are in `PATH` |
| `value({ get, set })` | a file with one value, as a line of text |
| `file({ get, set })`, `file({ get, write })` | a file, byte for byte |
| `events(target, type, format)` | a file that goes on: a line for each event |
| `feed()` | the same for what the page passes to its `push()` |
| `(...args) => result` | a command that prints its result, and a function for JavaScript |
| `command(f)` | a command with standard input and output |
| `object(f)` | a JavaScript object, for JavaScript processes |

All functions may be async. Those of files and commands get a **context** with `signal`, an
`AbortSignal` that fires when the process closes the file, ends or is killed, and `pid`.

### Values and files

`get(context)` runs when somebody starts to read. What it returns is text, bytes, a `Blob`,
or anything else as JSON. If it returns an async iterable, such as an async generator, or
a `ReadableStream`, the file goes on until that ends. The next item is asked for when the
one before has been read.

`value()` adds the newline that a line needs, and takes one away before `set(text)`.
`set()` is called for every `write()`, with all that was written since the file was opened,
so `echo purple > /page/hue` fails at once if `set()` throws.

`file()` adds and removes nothing. `set(text, { bytes })` is called once, when the last
process that has the file open closes it, and not if a signal killed that process. If
it throws, `close()` fails, and most shells do not look at that. `write(bytes)` gets the
data as it comes instead, and the writer waits for it.

`>>` works where there is a `get`: `set()` gets the old text with the new behind it.

Without `get`, the file cannot be read, and without `set` or `write`, not written, not
even by root. Files have no size: `ls` shows 0, and an editor that trusts that thinks
they are empty. They cannot be sought in, like a pipe.

### Streams of events

`events(target, type, format)` listens while somebody reads. `format(event)` returns the
line, or `undefined` to leave the event out. `type` may be an array.

```js
keys: events(document, "keydown", (e) => (e.ctrlKey ? undefined : e.key)),
```

`feed()` is for everything else. Every reader gets every line that is pushed after its
first read. Nothing is dropped for a slow reader: the lines wait in the page's memory.

```js
const news = feed();
await boot({ page: { news } });
socket.onmessage = (m) => news.push(m.data);
```

### Functions

A plain function gets the arguments of its command as strings. What it returns is printed
as a line; an iterator or a stream is printed as it goes, and `undefined` not at all. If it
throws, the message goes to standard error and the status is 1.

```js
bin: {
  add: (a, b) => Number(a) + Number(b),
  async *countdown(n) { for (; n > 0; n--) yield n, await sleep(1000); },
}
```

`command(f)` is for one that reads input or needs more control. `f` gets the context
with, besides,

- `argv`, with the command first, `cwd` and `env`
- `stdin`: an async iterable of bytes, with `text()`, `bytes()`, and `lines()`, an async
  iterable of strings
- `stdout` and `stderr`, with `write(text or bytes)`, whose promise resolves when the
  process has taken it

and returns the exit status, or nothing for 0.

```js
bin: {
  // cat README.md | render
  render: command(async ({ stdin }) => { preview.innerHTML = marked(await stdin.text()); }),
  // confirm "Delete it?" && rm x
  confirm: command(({ argv }) => (confirm(argv.slice(1).join(" ")) ? 0 : 1)),
}
```

A command takes input only when `f` asks for it, so one in the body of a `while read` loop
leaves the rest for the loop.

### Objects

`object(f)` hands a JavaScript process a `MessagePort`, an `OffscreenCanvas`, a `File`, or
anything else that `postMessage()` can carry. `f` runs for each process that asks. It gets
`pid`, a `signal` that fires when the process ends, and `transfer(x)`, which marks what has
to move and not be copied, and returns it.

```js
canvas: object(({ transfer }) => transfer(element.transferControlToOffscreen())),
```

## From JavaScript processes

Files are files: `sys.readFile("/page/title")`, `sys.open()`, `sys.poll()`. And commands are
programs, for `sys.spawn()`. Besides, there is

- **`sys.page.call(name, ...args)`**, which calls a plain function and returns its result.
  It is synchronous, like all of `sys`. Arguments and result go through JSON, so numbers
  stay numbers. What the page throws is thrown as a `sys.PageError` with its `name` and
  `message`.
- **`await sys.page.take(name)`**, which gets an `object()`.

```js
#!/bin/js
const n = sys.page.call("bin/add", 1, 2);
const canvas = await sys.page.take("canvas");
```

A blocking call and the event loop do not mix: while a program is in `call()`, `read()` or
`sleep()`, no message arrives on a port that it took. [`life.js`](../examples/demo/life.js)
draws on the demo's canvas.

## When things go wrong

| | |
|---|---|
| The page is slow | The process sleeps in its system call. There is no timeout. ^C and `timeout` work, and the page hears by `signal` |
| `get`, `set` or `write` throws | The call fails. An error whose `code` is a name like `"EACCES"` gives that one. `NotAllowedError` and `NotFoundError` of the browser give `EACCES` and `ENOENT`. All others give `EIO`, and go to `onPageError` |
| A signal with a handler, or ^C at a shell's `read` | The call returns `EINTR`, or starts again. Nothing of a stream is lost: a line that was on its way is there for the next read |
| The process is killed | `signal` fires. A write that the page has already been given is not taken back |
| The page takes something back | Whoever has it open gets `ENODEV`, from calls that wait too, and `signal` fires. New ones find nothing |
| The page navigates away or is closed | The machine goes with it, like all workers of a page |
| Too much at once | An open file of `/page`, a command that runs, a terminal but the console and a JavaScript process take one channel each, and `/page` itself and `/bin/pageexec` take one each. There are 64, and then opening fails with `EAGAIN` |

## How it works

`/page` is a file system in the kernel, `drivers/misc/jarvis-page.c` in
`linux/js/linux.patch`, mounted by `/init`. It uses the same device as `/dev/js`: each open
file is a channel with a 64 KiB window of its own, half for each direction. A read rings
the bell and sleeps, the machine's worker posts a message to the page, `web/jarvis/page.js`
there calls the function, and the answer comes back the same way with an interrupt.

So nothing waits on the page but the process that asked. A synchronous call from
JavaScript needs nothing new either: it is a system call, and those already block.

The page sends the names whenever they change. After `expose()`, its answers to processes
wait until the kernel has made the change, so a command that offers a file has done so
when it exits.

A file of a command holds `#!/bin/page`, so the kernel runs `/bin/page FILE ARG...`
(`linux/js/page.c`). An `ioctl` on the file gives it a descriptor for one call. Over that,
the page sends one message at a time: write this to standard output, read some input, exit.
A C program can make the same `ioctl`, or run the command.

An object cannot go through a file. The file has a ticket in it, a random name, that the
worker shows to the page for the object, for as long as it has the file open. So the
file's permissions and mount still decide who gets it.

## What it costs

Milliseconds each, from `pagetest.js`, on one shared 4-core cloud machine:

| | Firefox 162 | Node 22 |
|---|---|---|
| `sys.page.call()` of a function that adds two numbers | 2.5 to 2.8 | 1.6 to 2.6 |
| `sys.readFile()` of a `value()` | 1.0 to 1.9 | 0.7 to 1.6 |

That is five to seven system calls, some of which sleep. Nearly all of it is the guest, which runs
the kernel's side of going to sleep and waking up. The page's part, a message there and one
back, takes some tens of microseconds, plus what the function itself needs. For something
sixty times a second, hand over an `object()`.

## What was tested

`scripts/check-page.sh firefox` runs `linux/js/pagecheck.sh` in the guest, against a page
that offers what `web/pagetest.js` does. Without `firefox`, it does that under Node.
`scripts/check-demo.sh` types commands into `examples/demo` and looks at the page after each, and
`web/check-terminals.js` uses `examples/terminals`: shells of their own, sizes, closing one, leaving
one, all 48, and a machine that stops. `web/check-playground.js` runs the samples of
`examples/playground` and other programs that fault, end, hang, print without end or do not compile.
Those are the checks `demo-firefox`, `terminals-firefox` and `playground-firefox`.

`web/check-exec.js` does what [Running programs](#running-programs) says with three machines under
Node, and in Firefox: failures, timeouts, 5 MiB both ways, 100 at once. It does the same for
[More terminals](#more-terminals), with objects that keep what they are told to show: sizes, ^C, ^Z
and `fg`, vim twice, tmux twice, gdb, a slow terminal, hanging up, 30 at once. With real ones, that
is in [terminal.md](terminal.md#results-2026-12-27). And `examples/env` is
built, type-checked and run, under Node and in Firefox. Those are the checks `exec`,
`exec-firefox`, `example` and `example-firefox`.

Vite 7.3 was tried by hand, its server and what it builds.

Not tested: other browsers, other bundlers, xterm.js, `boot()` in a page that is itself in a frame, and a
stream that runs for hours.

## Provisional choices

These are the ones that would be hard to change once pages and scripts depend on them.

1. **Files and commands under `/page`,** and not a call in `sys` alone. That is what makes
   it work for the shell and for C.
2. **`/page/bin` is in `PATH`, last,** so a page cannot replace a program of the guest.
3. **`value()` sets on every write, `file()` once at the end.** The first can report
   errors to a shell. The second never shows the page half a document.
4. **A plain function gets strings from a shell and JSON values from JavaScript.** The
   same function serves both, and has to convert if it cares.
5. **JSON for `sys.page.call()`,** so no bytes, dates or cycles. Those are for `object()`
   and files.
6. **The terminal is `write()` and `onData()`,** as in xterm.js, with `size` and
   `onResize()` if it can.
7. **`exec()` is `user`'s, and `readFile()` is root's.** The first is what somebody at the console
   would do, and the second what somebody with the disk in hand would.
8. **A login shell in `openTerminal()`** if nothing else is said, and `close()` is a hangup and
   not a kill.
