#!/bin/js
// Checks the claims that docs/js-processes.md makes, from inside a JavaScript
// process. linux/js/check.sh has those that need a shell.
const { O, PROT, MAP, SysError } = sys;
let failures = 0;
const check = (ok, what) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures++;
};
/** The error that f throws, by its code or name. */
const thrown = (f) => {
  try {
    f();
  } catch (e) {
    return e.code ?? e.name;
  }
  return "nothing";
};
const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);
const bytes = (n, f = (i) => i * 31) => Uint8Array.from({ length: n }, (_, i) => f(i));
const PAGE = 4096;
const self = sys.argv[0];

// Child modes, for the parts that need another process.
const mode = sys.argv[1];
if (mode === "exit") sys.exit(Number(sys.argv[2]));
if (mode === "env") console.log(sys.argv.slice(2), sys.env.K), sys.exit(0);
if (mode === "spin") for (;;);
if (mode === "wait-usr1") {
  let got = 0;
  sys.signal("SIGUSR1", () => got++);
  console.log("ready");
  while (!got) sys.checkSignals();
  sys.exit(40 + got);
}
if (mode === "fds") console.log(sys.readdir("/proc/self/fd").map((e) => Number(e.name)).filter((n) => n < 100).sort((a, b) => a - b).join(" ")), sys.exit(0);

function files() {
  const f = "/tmp/jstest";
  const data = bytes(200_000);
  sys.writeFile(f, data, 0o640);
  check(same(sys.readFile(f), data), "200,000 bytes through a file");
  const st = sys.stat(f);
  check(st.size === 200_000 && st.isFile && (st.mode & 0o777) === 0o640, "stat()");
  const fd = sys.open(f, "r+");
  check(fd === 3, "descriptors start at 3, as in any process");
  check(sys.lseek(fd, 6e9) === 6e9 && sys.write(fd, "x") === 1 && sys.fstat(fd).size === 6e9 + 1, "offsets past 4 GiB");
  check(same(sys.pread(fd, 10, 5), data.subarray(5, 15)), "pread()");
  sys.ftruncate(fd, 3);
  check(sys.fstat(fd).size === 3, "ftruncate()");
  sys.close(fd);
  check(thrown(() => sys.close(fd)) === "EBADF", "errors are thrown, with their codes");
  check(thrown(() => sys.open("/no/such")) === "ENOENT", "ENOENT");
  sys.unlink(f);
  const v = [new Uint8Array(3), new Uint8Array(5)];
  const [r, w] = sys.pipe();
  const iov = (list) => sys.struct(
    new Uint8Array(new Int32Array(list.flatMap((b) => [0, 0, b.length, 0])).buffer),
    Object.fromEntries(list.map((b, i) => [16 * i, b])));
  check(sys.syscall("writev", w, iov([bytes(3), bytes(5)]), 2) === 8, "writev(): structs with pointers in them");
  check(sys.syscall("readv", r, iov(v.map(sys.out)), 2) === 8 && same(v[1], bytes(5)), "and readv(), to several places");
  check(thrown(() => sys.syscall("write", w, 0x10000, 4)) === "EFAULT", "an integer is not a pointer");
  check(thrown(() => sys.syscall("clone", 17, 0)) === "ENOSYS", "there is no fork");
  sys.close(r), sys.close(w);
}

function processes() {
  const [r, w] = sys.pipe();
  let pid = sys.spawn("echo", ["echo", "from busybox"], { fds: [0, w, 2] });
  sys.close(w);
  check(sys.text(sys.readAll(r)) === "from busybox\n", "spawn() of an ordinary program, with a pipe");
  sys.close(r);
  let s = sys.wait(pid);
  check(s.pid === pid && s.code === 0, "and wait()");
  s = sys.wait(sys.spawn(self, [self, "exit", "7"]));
  check(s.code === 7, "spawn() of a JavaScript one, and its exit code");
  const [r2, w2] = sys.pipe();
  pid = sys.spawn(self, [self, "env", "a b", ""], { env: { K: "v=1", PATH: "/bin" }, fds: { 0: 0, 1: w2, 2: 2 } });
  sys.close(w2);
  check(sys.text(sys.readAll(r2)) === '["a b",""] v=1\n', "arguments and environment");
  sys.wait(pid);
  sys.close(r2);
  const [r3, w3] = sys.pipe();
  // 0 and 1 trade places, and nothing else may leak.
  sys.wait(sys.spawn(self, [self, "fds"], { fds: { 0: 1, 1: w3, 2: 2 } }));
  sys.close(w3);
  check(sys.text(sys.readAll(r3)) === "0 1 2 3\n", "a child has the descriptors it was given, and no more");
  sys.close(r3);
  check(thrown(() => sys.spawn("/no/such")) === "ENOENT", "a program that is not there");
  check(thrown(() => sys.wait()) === "ECHILD", "wait() with no children");
  pid = sys.spawn(self, [self, "spin"]);
  sys.sleep(0.2);
  check(sys.wait(pid, { nohang: true }) === undefined, "wait() with nohang");
  sys.kill(pid, "SIGKILL");
  check(sys.wait(pid).signal === "SIGKILL", "SIGKILL ends an endless loop");
  pid = sys.spawn(self, [self, "spin"]);
  sys.kill(pid, "SIGTERM");
  check(sys.wait(pid).signal === "SIGTERM", "so does SIGTERM");
}

function signals() {
  const me = sys.getpid();
  const got = [];
  sys.signal("SIGUSR1", (n) => got.push(n));
  sys.kill(me, "SIGUSR1");
  check(got.length === 1 && got[0] === 10, "a signal to oneself is handled before kill() returns");
  // Another process sends one while this one is blocked.
  const [r, w] = sys.pipe();
  let pid = sys.spawn("sh", ["sh", "-c", `usleep 200000; kill -USR1 ${me}; usleep 200000; echo done`], { fds: [0, w, 2] });
  sys.close(w);
  check(sys.text(sys.read(r)) === "done\n" && got.length === 2, "read() restarts after a handler");
  sys.wait(pid);
  sys.signal("SIGUSR1", (n) => got.push(n), { restart: false });
  const [r2, w2] = sys.pipe();
  pid = sys.spawn("sh", ["sh", "-c", `usleep 200000; kill -USR1 ${me}`]);
  check(thrown(() => sys.read(r2)) === "EINTR" && got.length === 3, "or not, if the handler says so");
  sys.wait(pid);
  sys.signal("SIGUSR1", () => { throw new Error("from the handler"); });
  check(thrown(() => sys.kill(me, "SIGUSR1")) === "Error", "a handler can throw");
  sys.signal("SIGUSR1", "ignore");
  sys.kill(me, "SIGUSR1");
  check(true, "an ignored signal is");
  check(thrown(() => sys.signal("SIGKILL", () => {})) === "EINVAL", "nobody handles SIGKILL");
  for (const x of [r, r2, w2]) sys.close(x);
  // A child that computes, and only looks for signals.
  const [r3, w3] = sys.pipe();
  pid = sys.spawn(self, [self, "wait-usr1"], { fds: [0, w3, 2] });
  sys.read(r3);
  sys.kill(pid, "SIGUSR1");
  check(sys.wait(pid).code === 41, "checkSignals() in a program that makes no calls");
  sys.close(r3), sys.close(w3);
  const t = sys.now(1);
  sys.sleep(0.15);
  check(sys.now(1) - t >= 0.15, "sleep()");
}

function capabilities() {
  const m = sys.mmap(3 * PAGE);
  check(m.valid && m.length === 3 * PAGE && m.permissions === "W LM C VMEM R", "mmap() returns a capability");
  const data = bytes(100);
  m.write(PAGE - 50, data);
  check(same(m.read(PAGE - 50, 100), data), "memory reads back");
  const part = m.narrow(64, 16, "R W");
  check(part.length === 16 && part.base === m.base + 64 && part.permissions === "W R", "narrow()");
  part.write(0, "0123456789abcdef");
  check(sys.text(m.read(64, 16)) === "0123456789abcdef", "is the same memory");
  check(thrown(() => part.read(8, 9)) === "EFAULT", "with bounds");
  check(thrown(() => part.narrow(0, 32).read(0, 1)) === "EFAULT", "which cannot grow again");
  const ro = m.narrow(0, 64, "R");
  check(thrown(() => ro.write(0, "x")) === "EFAULT", "nor can permissions");
  check(ro.narrow(0, 8, "R W").permissions === "R", "come back");
  check(thrown(() => sys.munmap(part)) === "EINVAL", "only the owner can unmap");
  // System calls through a capability.
  const [r, w] = sys.pipe();
  check(sys.syscall("write", w, part, 16) === 16, "write() from a capability");
  check(sys.syscall("read", r, m.at(200, 16), 16) === 16 && sys.text(m.read(200, 16)) === "0123456789abcdef", "read() to part of one");
  check(thrown(() => sys.syscall("write", w, part.at(8), 16)) === "EFAULT" || sys.read(r).length === 8, "and the kernel checks the bounds");
  sys.close(r), sys.close(w);
  // Capabilities in memory.
  m.store(512, part);
  const back = m.load(512);
  check(back.valid && back.base === part.base && back.length === 16, "a capability can be stored and loaded");
  m.write(512, m.read(512, 8));
  check(!m.load(512).valid, "but not by copying its bytes");
  m.store(520, 1234);
  check(m.load(520).address === 1234 && !m.load(520).valid, "an integer is no capability");
  check(thrown(() => m.load(4)) === "EINVAL" && thrown(() => ro.load(64)) === "EFAULT", "bad loads are errors, not crashes");
  // Handles.
  part.drop();
  check(thrown(() => part.read(0, 1)) === "TypeError", "a dropped capability is gone");
  check(thrown(() => new sys.Cap({}, [1])) === "TypeError", "and nobody can make one up");
  let n = 0;
  const many = [];
  const full = thrown(() => { for (;; n++) many.push(m.narrow(0, 8)); });
  check(full === "EMFILE" && n > 900, `a process can hold about a thousand (${n})`);
  many.forEach((c) => c.drop());
  // Signals wait while a capability is dropped, since garbage collection does that.
  let seen = 0;
  sys.signal("SIGUSR1", () => seen++);
  const late = m.narrow(0, 8);
  const sender = sys.spawn("sh", ["sh", "-c", `usleep 100000; kill -USR1 ${sys.getpid()}`]);
  for (const t = performance.now(); performance.now() - t < 400; );
  late.drop();
  const early = seen;
  sys.getpid();
  check(early === 0 && seen === 1, "drop() runs no handlers, and the next call does");
  sys.wait(sender);
  sys.signal("SIGUSR1", "default");
  sys.munmap(m);
  check(thrown(() => m.read(0, 1)) === "EFAULT", "unmapped memory is EFAULT");
  check(thrown(() => m.load(0)) === "EFAULT", "also for load()");
  // Its own stub is out of reach.
  const map = sys.text(sys.readFile("/proc/self/maps")).split("\n").find((l) => l.includes("/bin/js"));
  const text = parseInt(map, 16);
  check(thrown(() => sys.syscall("munmap", text, PAGE)) === "EINVAL", "a program cannot unmap its stub by address");
  check(thrown(() => sys.mmap(PAGE, PROT.READ, MAP.PRIVATE | MAP.ANONYMOUS | MAP.FIXED, -1, 0, text)) === "ERESERVATION", "nor map over it");
}

async function garbage() {
  // Nobody can ask for a collection, so make some and wait. These never fit at once.
  const m = sys.mmap(PAGE);
  const kept = m.narrow(8, 8, "R");
  m.write(8, "kept");
  let made = 0;
  const lose = (n) => { for (let i = 0; i < n; i++, made++) m.narrow(0, 8); };
  const end = performance.now() + 20_000;
  while (made < 3000 && performance.now() < end) {
    try {
      lose(100);
    } catch (e) {
      if (e.code !== "EMFILE") throw e;
      const junk = []; // small objects: V8 is slow to react to big buffers
      for (let i = 0; i < 2e6; i++) junk.push({ i });
    }
    await new Promise((f) => setTimeout(f, 10));
  }
  check(made >= 3000, `garbage collection drops capabilities (${made} made, table of 1024)`);
  check(sys.text(kept.read(0, 4)) === "kept" && m.valid && m.read(8, 1)[0] === 107, "but not those still in use");
  sys.munmap(m);
}

function misc() {
  check(sys.isatty(0) === false || sys.isatty(0) === true, "isatty()");
  const [r, w] = sys.pipe();
  check(sys.poll([[r, "in"], [w, "out"]], 0).map((p) => p.in || p.out).join() === "false,true", "poll()");
  sys.write(w, "x");
  check(sys.poll([[r, "in"]])[0].in, "and again");
  sys.close(r), sys.close(w);
  sys.mkdir("/tmp/jsdir");
  sys.writeFile("/tmp/jsdir/f", "");
  sys.symlink("f", "/tmp/jsdir/l");
  check(sys.readdir("/tmp/jsdir").map((e) => `${e.name}:${e.type}`).sort().join() === "f:file,l:link", "readdir()");
  check(sys.readlink("/tmp/jsdir/l") === "f", "readlink()");
  sys.chdir("/tmp/jsdir");
  check(sys.getcwd() === "/tmp/jsdir", "chdir() and getcwd()");
  sys.chdir("/");
  sys.unlink("/tmp/jsdir/f"), sys.unlink("/tmp/jsdir/l"), sys.rmdir("/tmp/jsdir");
  check(sys.text(sys.readFile("/proc/self/comm")).trim() === "jstest.js", "/proc knows it by the program's name");
}

files();
processes();
signals();
capabilities();
await garbage();
misc();
console.log(`jstest: ${failures} failed`);
sys.exit(failures ? 1 : 0);
