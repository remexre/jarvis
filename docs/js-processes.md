# JavaScript processes

A process on jarvis can be a JavaScript program. Its code runs in a web worker,
outside the machine. Linux sees an ordinary process with a pid, file descriptors
and signals, and the program's system calls are real ones, made in the guest over
the [CHERI ABI](cheri-linux.md#the-system-call-abi).

```sh
~ $ cat hi.js
#!/bin/js
const [r, w] = sys.pipe();
const pid = sys.spawn("ls", ["ls", "/"], { fds: [0, w, 2] });
sys.close(w);
console.log(`pid ${sys.getpid()} got ${sys.readAll(r).length} bytes, status ${sys.wait(pid).code}`);
~ $ chmod +x hi.js; ./hi.js | cat
```

Everything marked **provisional** below is a first choice that nobody has had to
live with yet.

## How it works

```
 web worker                 machine worker               guest
 ----------                 --------------               -----
 program                    wasm hart                    /bin/js, the stub
   sys.read(3, buf)
   request -> shared buffer
   Atomics.wait             copies it to the window
                            raises an interrupt    ->    driver wakes the stub
                                                         stub makes the ecall
                            copies the reply       <-    stub rings
   wakes, returns
```

Every JavaScript process is a pair: a worker that has the program, and `/bin/js`, a
purecap C program of about 400 lines that has everything the kernel cares about. The
stub does one thing at a time, for one worker, and never runs on its own account.

The two sides meet in a **window**: 64 KiB of guest RAM that the driver
(`linux/js/linux.patch`) allocates when the stub opens `/dev/js`. The machine worker
copies between it and a `SharedArrayBuffer` of the same layout
(`web/jarvis/protocol.js`): 1 KiB of header, 63 KiB of data. The driver tells the machine
where the window is through a small device, `crates/core/src/jsport.rs`, that also
has a doorbell and an interrupt. The device does not interpret the messages.

**Guest RAM is not shared.** A worker sees its own buffer and nothing else. That
costs a copy each way, and is what keeps capabilities worth something: a worker with
a view of RAM could write anything anywhere.

### Finding the program

`/bin/js FILE ARG...` runs a file from the guest's file system, and `js -e SOURCE`
its argument. A file that starts with `#!/bin/js` and is executable is a program like
any other: the kernel handles `#!` itself, so `execve`, `PATH`, permissions and
`posix_spawn` from C all work unchanged. The stub starts the worker, and the worker
then opens, reads and closes the file with its own first system calls.

The program is an ES module. It can use `await` at the top level. It cannot
`import` other files of the guest yet.

### The life of the pair

| What happens | Result |
|---|---|
| The program ends | `exit(0)` |
| An uncaught error, or one in a callback or a rejected promise | printed on descriptor 2, `exit(1)` |
| `sys.exit(n)` | `exit_group(n)` in the stub |
| The stub dies, from a signal, `kill -9` or anything else | the driver's `release` closes the channel, and the machine terminates the worker, even in an endless loop |
| `sys.exec()` succeeds | the same: the channel is closed on exec. If the new program is JavaScript too, it gets a new worker and keeps the pid |
| The worker dies on its own | the stub says so on descriptor 2 and dies of `SIGABRT`. Browsers do not always report this; when one does not, the process hangs until it is killed |

A stopped process (`SIGSTOP`, ^Z) stops at its next system call, not before: nothing
can pause a worker.

## Capabilities

JavaScript cannot hold a tag, so the stub holds a program's capabilities, in a
table in its own memory. That is the main change from the first sketch, which had the
table in the VM. In the guest, they are real capabilities the whole time: the hart
narrows them, the kernel checks them, and there is no second implementation of the
rules to get wrong or to trust.

A program holds `Cap` objects. Inside each is a **handle**: a slot number, and a
count of how often the slot has been used.

- **Made** only from what a system call returns (`mmap` and friends), from a
  capability in memory (`load`), or from another one (`narrow`).
- **Narrowed** by the stub with the bounds and permission instructions. Asking for
  more than there is gives an untagged result, and using that is `EFAULT`.
- **Dropped** with `drop()`, or `using`. The count makes an old handle fail, not find
  the slot's next owner. The table has 1024 slots, and a full one is `EMFILE`.
  Dropping a capability only empties its slot. The memory stays mapped, and other
  copies still work.
- **Dropped by garbage collection** too, as a fallback. It only happens while the
  program awaits something, so a synchronous one has to use `drop()`. It also
  waits until the browser wants memory back: the browser does not know that the table
  is filling up, so a program that makes little other garbage can still get `EMFILE`.
- **Not forged.** There are two layers. The stub looks handles up in its own table,
  so a worker that sends made-up numbers can reach only what its own process holds
  anyway. And within a program, the handle is a private field, and `sys` offers no
  way to turn a number into a `Cap`, so code that was not given one cannot get it.

An integer passed as a pointer is untagged, and `EFAULT`. So a program cannot touch
its own stub's memory, even with raw system calls: it has no capability to it.
The exception is `/proc/self/mem`. The kernel lets any process write its own memory
through that file, and does not ask for a capability.

**This is not a browser sandbox.** The program can call `fetch`, use
IndexedDB, or start workers, like any script of the page's origin. Capabilities limit
what it can do in the guest. What it cannot reach is the page itself, with its document
and its variables, except for [what the page offers](embedding.md).

### Where buffers live

Strings and bytes passed to a call are copied to the window, and the kernel gets a
capability to exactly that part of it, rounded up only where the format needs it. The
rounding reaches nothing but padding.

The window cannot hold tags: the kernel gives shared mappings of files no C. So a
struct with pointers in it (`iovec`, `argv`) is built in the stub's private memory.
The runtime sends its bytes and a list of pointers to put in.

## Signals

Dispositions are the kernel's, so everything that has no handler works as usual,
including ^C for the foreground process group.

A handler is a JavaScript function. The stub catches the signal and notes it, and the
runtime runs the function:

- **in a system call**, which is interrupted. After the handler, `read`, `write`,
  `open`, `wait` and `sleep` start again, unless the handler was installed with
  `{ restart: false }`: then they throw `EINTR`. `poll` and `sys.syscall()` always
  throw it, as with `SA_RESTART` in C.
- **in `sys.checkSignals()`**, for a program that computes. That reads one word of
  shared memory if nothing is waiting.
- **not otherwise.** Nothing interrupts JavaScript that is running.

A signal between the request and the `ecall` is not lost: the stub's handler moves
the program counter past the call, and the runtime runs the handler and asks again.

## The API

**Provisional**, all of it. `sys` is a global. Calls are synchronous, and errors are
thrown as `sys.SysError`, with `code` (`"ENOENT"`), `errno` and `syscall`. Times are in
seconds. `web/jarvis/sys.js` is the reference.

| | |
|---|---|
| The process | `argv` (the program first), `env`, `getpid`, `getppid`, `exit`, `exec` |
| Files | `open(path, flags, mode)`, `close`, `read(fd, n or view)`, `write`, `writeAll`, `readAll`, `pread`, `pwrite`, `lseek`, `ftruncate`, `pipe`, `dup`, `dup2`, `stat`, `fstat`, `poll`, `isatty`, `readFile`, `writeFile` |
| Directories | `readdir`, `mkdir`, `rmdir`, `unlink`, `rename`, `symlink`, `readlink`, `chmod`, `chdir`, `getcwd` |
| Children | `spawn(path, argv, { env, fds, pgroup })`, `wait(pid, { nohang, untraced })`, `kill` |
| Signals | `signal(name, f or "ignore" or "default", { restart })`, `checkSignals` |
| Time | `sleep`, `now(clock)` |
| Memory | `mmap`, `munmap`, and a `Cap`'s `narrow`, `read`, `write`, `load`, `store`, `at`, `drop` |
| The page | `page.call`, `page.take`: see [embedding.md](embedding.md#from-javascript-processes) |
| Anything else | `syscall(name, ...args)`, and `syscallCap` for calls that return a pointer |

`console.log` writes to descriptor 1 and `console.error` to 2.

There is **no `fork`**: a worker cannot be copied. `spawn` is `posix_spawn`. A child
gets the descriptors named in `fds` and no others, because `sys` opens everything
close-on-exec.

`sys.syscall()` takes integers, a BigInt for a 64-bit argument, strings and bytes to
point to, `sys.out(view)` for memory that the call fills in, a `Cap`, and
`sys.struct()` for memory with pointers in it:

```js
// writev(fd, [{ "ab", 2 }, { "cd", 2 }], 2)
const iov = new Uint8Array(new Int32Array([0, 0, 2, 0, 0, 0, 2, 0]).buffer);
sys.syscall("writev", 1, sys.struct(iov, { 0: "ab", 16: "cd" }), 2);
```

## What a call costs

Microseconds each, from `jsbench.js` and `jsbench` (`linux/js/bench.c`), on one
shared 4-core cloud machine. They vary by a quarter from run to run.

| | JavaScript, Firefox 162 | C, Firefox 162 | JavaScript, Node 22 | C, Node 22 |
|---|---|---|---|---|
| `getppid()` | 89 | 16 | 75 | 12 |
| `read()` of 64 bytes | 109 | 22 | 85 | 11 |
| `read()` of 60 KiB from `/dev/zero` | 1219 | 1776 | 1123 | 942 |
| `write()` of 60 KiB to `/dev/null` | 107 | 18 | 99 | 11 |
| `spawn()` and `wait()` for `true` | 15,200 | 17,700 | 13,500 | 10,700 |

So a call from JavaScript costs five to eight times what one from C does, and the
difference is about 80 us whatever the call. Each takes the guest about 1,300
instructions: the call itself, the stub, and an `ioctl` to wait for the next one.
The rest is two workers waking each other.

It took 6,200 instructions and 260 us before two changes. The driver looks for the
next request before it sleeps, and the machine worker holds the guest for up to
50 us after a reply if the program has been quick to ask again. While it does, the
rest of the guest waits.

A program that computes is not slowed by any of this. It runs at the browser's own
speed, on its own core, beside the one hart.

## Results, 2026-12-25

`scripts/check-js.sh` boots the machine and runs `linux/js/check.sh`: 63 checks of
the claims above from inside a program, 20 from a shell, and runs of 400 random file
system calls each, made by `replay.js` and by its C twin and compared line by line:
descriptors, results, errors and data.

| | Runs compared | Result |
|---|---|---|
| Firefox 162, headless, Linux | seeds 1 to 20, 300 to 344 and 400 to 444 | all checks pass, all runs match |
| Node 22, in worker threads | seeds 1 to 20, 100 to 159 and 200 to 259 | the same |

^C, ^Z and a `SIGINT` handler were tried by hand, with real key presses in the page.

The random runs found one bug, in the runtime. A worker could be woken by the
notification of the reply before, and read a reply that was not there yet. They also
turned up one difference that is not a bug: musl's `pwrite()` works around Linux's
habit of appending to a file opened with `O_APPEND`, and `sys.pwrite()` does not.

## What this does not test

- **Other browsers.** Firefox 162 on Linux is the only one it has run in.
- **A worker that dies on its own**, in a browser. It works under Node, where the
  worker's exit is reported.
- **Many processes at once, beyond a try by hand.** 64 slept and called side by side,
  and numbers 65 to 70 failed cleanly: there are 64 channels. The checks use three.
- **Epoll, sockets, threads, and most of the calls that only `sys.syscall()` reaches.**
- **A hostile worker.** The machine and the stub check every offset, length and handle
  that a worker gives them, but nobody has fuzzed that.
- **The driver and the port against Sail.** Sail has no such device.

## Provisional choices

These are the ones that would be hard to change once programs depend on them.

1. **The shape of `sys`:** a global, synchronous, that throws. The other candidate was
   something like Node's `fs`, which would run existing code but is a worse fit for
   `spawn`, signals and capabilities.
2. **`#!/bin/js` and ES modules.** Programs are files in the guest, not registered with
   the page.
3. **`Cap` objects with explicit `drop()`**, and handles that live in the stub. Garbage
   collection is only a fallback.
4. **No sandbox.** A program has the page's own powers in the browser.
5. **The driver.** `/dev/js` is a kernel patch of 250 lines. There is a way without one,
   polling through `/dev/mem`, but then nobody would notice when a stub dies.
