#!/bin/js
// Makes the same random system calls as replay.c and prints what came back.
const [, seed, count] = sys.argv;
let state = (Math.imul(Number(seed), 2654435761) + 1) >>> 0;
const rnd = (n) => {
  state ^= state << 13;
  state ^= state >>> 17;
  state = (state ^ (state << 5)) >>> 0;
  return (state >>> 3) % n;
};
const rfd = () => {
  if (rnd(12)) return 3 + rnd(9);
  const fd = rnd(60) - 5;
  return fd >= 0 && fd < 3 ? 40 : fd;
};
const name = () => ["a", "b", "d", "d/x", "d/y", "e", "e/z", "no/such", "a/b", ""][rnd(10)];
const hash = (b) => b.reduce((h, x) => Math.imul(h ^ x, 16777619), 2166136261 | 0) >>> 0;
const hex = (h) => h.toString(16).padStart(8, "0");
const err = (f) => {
  try {
    return f() ?? 0;
  } catch (e) {
    if (e instanceof sys.SysError) return -e.errno;
    throw e;
  }
};
const { O } = sys;
const flags = [O.RDONLY, O.WRONLY, O.RDWR, O.RDWR | O.CREAT, O.WRONLY | O.CREAT | O.TRUNC,
  O.RDWR | O.CREAT | O.EXCL, O.WRONLY | O.APPEND | O.CREAT, O.RDONLY | O.DIRECTORY];
const some = () => (rnd(4) ? rnd(300) : rnd(61000));
const far = () => rnd(100000) * (rnd(8) ? 1 : 100000);
const data = (f) => {
  let b = new Uint8Array();
  const r = err(() => (b = f()).length);
  return `${r} ${hex(hash(b))}`;
};

sys.signal("SIGPIPE", "ignore");
const lines = [];
for (let i = 0; i < Number(count); i++) {
  const op = rnd(20);
  let s;
  if (op <= 2) {
    const [n, f] = [name(), flags[rnd(8)]];
    s = `open ${n} ${f.toString(8)} = ${err(() => sys.open(n, f, 0o600 | rnd(64)))}`;
  } else if (op === 3) {
    const fd = rfd();
    s = `close ${fd} = ${err(() => sys.close(fd))}`;
  } else if (op <= 6) {
    const [fd, n] = [rfd(), some()];
    s = `read ${fd} ${n} = ${data(() => sys.read(fd, n))}`;
  } else if (op <= 9) {
    const [fd, n, k] = [rfd(), some(), rnd(1 << 20)];
    s = `write ${fd} ${n} = ${err(() => sys.write(fd, Uint8Array.from({ length: n }, (_, i) => (k + i * 7) >> 2)))}`;
  } else if (op === 10) {
    const [fd, n, at] = [rfd(), rnd(2000), far()];
    s = `pread ${fd} ${n} ${at} = ${data(() => sys.pread(fd, n, at))}`;
  } else if (op === 11) {
    const [fd, n, at] = [rfd(), rnd(2000), far()];
    s = `pwrite ${fd} ${n} ${at} = ${err(() => sys.pwrite(fd, "p".repeat(n), at))}`;
  } else if (op === 12) {
    const [fd, at, whence] = [rfd(), rnd(100000) - 1000, rnd(4)];
    s = `lseek ${fd} ${at} ${whence} = ${err(() => sys.lseek(fd, at, whence))}`;
  } else if (op === 13) {
    let [fd, to] = [rfd(), rfd()];
    if (to > 40) to = 40;
    s = fd === to ? "same" : `dup3 ${fd} ${to} = ${err(() => sys.dup2(fd, to))}`;
  } else if (op === 14) {
    const p = new Int32Array([-1, -1]);
    s = `pipe = ${err(() => sys.syscall("pipe2", sys.inout(p), O.NONBLOCK))} ${p[0]} ${p[1]}`;
  } else if (op === 15) {
    const [fd, size] = [rfd(), rnd(90000)];
    s = `ftruncate ${fd} ${size} = ${err(() => sys.ftruncate(fd, size))}`;
  } else if (op === 16) {
    let st;
    let r;
    if (rnd(2)) {
      const n = name();
      r = err(() => void (st = sys.stat(n)));
      s = `stat ${n} = ${r}`;
    } else {
      const fd = rfd();
      r = err(() => void (st = sys.fstat(fd)));
      s = `fstat ${fd} = ${r}`;
    }
    if (r === 0) s += ` ${st.mode.toString(8)} ${st.nlink} ${st.isFile ? st.size : 0}`;
  } else if (op === 17) {
    const [a, b] = [name(), name()];
    s = `rename ${a} ${b} = ${err(() => sys.rename(a, b))}`;
  } else if (op === 18) {
    const n = name();
    if (rnd(3)) s = `mkdir ${n} = ${err(() => sys.mkdir(n, 0o755))}`;
    else if (rnd(2)) s = `unlink ${n} = ${err(() => sys.unlink(n))}`;
    else s = `rmdir ${n} = ${err(() => sys.rmdir(n))}`;
  } else {
    const list = sys.readdir(".").map((e) => e.name + (e.type === "dir" ? "/" : "")).sort();
    s = ["ls =", ...list].join(" ");
  }
  lines.push(`${i} ${op}: ${s}\n`);
}
sys.writeAll(1, lines.join(""));
