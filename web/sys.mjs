// System calls for JavaScript processes. This is what a program sees as `sys`.
// docs/js-processes.md documents it. The shape of this API is provisional.
import * as P from "./protocol.mjs";
import { ERRORS, SIGNALS, SYSCALLS } from "./numbers.mjs";
import { toParent } from "./platform.mjs";

const errorNames = new Map(Object.entries(ERRORS).map(([k, v]) => [v, k]));
const signalNames = new Map(Object.entries(SIGNALS).map(([k, v]) => [v, k]).reverse());
const encoder = new TextEncoder();
const decoder = new TextDecoder();
/** The most that one call moves. */
export const CHUNK = 60 << 10;
const EINTR = 4;
const NOT_STARTED = 512;
const AT_FDCWD = -100;
const WHOLE = 0xffffffff;

export class SysError extends Error {
  constructor(errno, call) {
    const code = errorNames.get(errno) ?? `E${errno}`;
    super(`${call}: ${code}`);
    this.name = "SysError";
    this.errno = errno;
    this.code = code;
    this.syscall = call;
  }
}

/** An error that a function of the page threw. `name` is its own. */
export class PageError extends Error {
  constructor({ name, message, code }) {
    super(message);
    this.name = name;
    this.code = code;
  }
}

const bytesOf = (v) =>
  typeof v === "string" ? encoder.encode(v)
  : ArrayBuffer.isView(v) ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength)
  : new Uint8Array(v);
const cString = (s) => {
  if (s.includes("\0")) throw new TypeError("a string for a system call cannot contain NUL");
  return encoder.encode(`${s}\0`);
};

// --- arguments -------------------------------------------------------------

/** Memory that a call fills in, and maybe reads first. */
class Out {
  constructor(view, inout) {
    this.bytes = bytesOf(view);
    this.length = this.bytes.length;
    this.inout = inout;
  }
}

/** A struct with pointers in it: bytes, and what to point to at which offsets. */
class Struct {
  constructor(size, fields, out) {
    this.bytes = typeof size === "number" ? new Uint8Array(size) : bytesOf(size);
    this.fields = Object.entries(fields).map(([at, v]) => [Number(at), v]);
    this.out = out;
  }
}

/** Part of the memory that a capability reaches. */
class Region {
  constructor(cap, offset, length) {
    Object.assign(this, { cap, offset, length });
  }
}

/** Lays one request out in the window. */
class Request {
  constructor(words, bytes) {
    this.words = words;
    this.bytes = bytes;
    this.end = P.HEADER;
    this.outs = [];
    this.table = { end: 0, parts: [], fixes: [], outs: [] };
  }
  // Aligned and padded so that a capability can have exactly these bounds, or
  // else reaches only padding.
  static #round(len) {
    return Math.max(8, 2 ** (Math.ceil(Math.log2(Math.max(len, 1))) - 7));
  }
  #reserve(from, len, size) {
    const a = Request.#round(len);
    const at = Math.ceil(from / a) * a;
    const end = at + Math.ceil(len / a) * a;
    if (end > size) throw new SysError(ERRORS.E2BIG, "request");
    return [at, end];
  }
  data(bytes) {
    const [at, end] = this.#reserve(this.end, bytes.length, P.WINDOW);
    this.bytes.set(bytes, at);
    this.end = end;
    return [P.DATA, at, bytes.length, 0];
  }
  struct(s) {
    const t = this.table;
    const [at, end] = this.#reserve(t.end, s.bytes.length, 32 << 10);
    t.end = end;
    t.parts.push([at, s]);
    for (const [off, v] of s.fields) t.fixes.push([at + off, v]);
    return [P.TABLE, at, s.bytes.length, 0];
  }
  /** One argument, as its four words. Outputs are placed later. */
  arg(v) {
    if (v === undefined || v === null || v === false) return [P.INT, 0, 0, 0];
    if (v === true) return [P.INT, 1, 0, 0];
    if (typeof v === "number") {
      if (!Number.isInteger(v) || v < -(2 ** 31) || v > WHOLE) throw new RangeError(`${v} does not fit a register`);
      return [P.INT, v, 0, 0];
    }
    if (typeof v === "string") return this.data(cString(v));
    if (v instanceof Cap) return [P.HANDLE, handleOf(v), 0, WHOLE];
    if (v instanceof Region) return [P.HANDLE, handleOf(v.cap), v.offset, v.length ?? WHOLE];
    if (v instanceof Struct) return this.struct(v);
    if (v instanceof Out) {
      const place = [P.DATA, 0, v.bytes.length, 0];
      this.outs.push([v, place]);
      return place;
    }
    if (ArrayBuffer.isView(v) || v instanceof ArrayBuffer || v instanceof SharedArrayBuffer) return this.data(bytesOf(v));
    throw new TypeError(`cannot pass ${typeof v} to a system call`);
  }

  /** Writes everything but what to do into the header. */
  write(args) {
    const w = this.words;
    // 64-bit integers take two registers, low half first.
    const list = args.flatMap((a) => (typeof a === "bigint" ? [Number(a & 0xffffffffn), Number((a >> 32n) & 0xffffffffn)] : [a]));
    if (list.length > 6) throw new TypeError("a system call takes six registers");
    const places = list.map((a) => this.arg(a));
    // The pointers in structs may point to more structs, which adds to the list.
    const t = this.table;
    const fixes = [];
    for (let i = 0; i < t.fixes.length; i++) fixes.push([t.fixes[i][0], this.arg(t.fixes[i][1])]);
    let tableAt = 0;
    if (t.end) {
      const block = new Uint8Array(t.end);
      for (const [at, s] of t.parts) block.set(s.bytes, at);
      [, tableAt] = this.data(block);
      w[P.FIX_OFF] = this.end;
      const need = this.end + fixes.length * 20;
      if (need > P.WINDOW) throw new SysError(ERRORS.E2BIG, "request");
      fixes.forEach(([at, p], i) => w.set([at, ...p], this.end / 4 + i * 5));
      this.end = Math.ceil(need / 8) * 8;
    }
    [w[P.TABLE_OFF], w[P.TABLE_LEN], w[P.FIX_COUNT]] = [tableAt, t.end, fixes.length];
    // Outputs last: those that are read too, then the rest.
    let from;
    let read = this.end;
    this.outs.sort(([a], [b]) => b.inout - a.inout);
    for (const [o, place] of this.outs) {
      const [at, end] = this.#reserve(this.end, o.bytes.length, P.WINDOW);
      from ??= at;
      place[1] = o.at = at;
      if (o.inout) this.bytes.set(o.bytes, at), (read = end);
      this.end = end;
    }
    this.tableAt = tableAt;
    const structs = t.parts.some(([, s]) => s.out);
    if (structs) from = Math.min(from ?? tableAt, tableAt);
    [w[P.IN_OFF], w[P.IN_LEN]] = [P.HEADER, read - P.HEADER];
    [w[P.OUT_OFF], w[P.OUT_LEN]] = from === undefined ? [0, 0] : [from, this.end - from];
    // The places of outputs that structs point to are only known now.
    fixes.forEach(([at, p], i) => w.set([at, ...p], w[P.FIX_OFF] / 4 + i * 5));
    for (let i = 0; i < 6; i++) w.set(places[i] ?? [P.INT, 0, 0, 0], P.ARGS + 4 * i);
    return structs ? P.TABLE_OUT : 0;
  }
  /** Copies the outputs to where the program wants them. */
  read(length) {
    for (const [o] of this.outs) o.bytes.set(this.bytes.subarray(o.at, o.at + Math.min(o.bytes.length, length)));
    for (const [at, s] of this.table.parts)
      if (s.out) s.bytes.set(this.bytes.subarray(this.tableAt + at, this.tableAt + at + s.bytes.length));
  }
}

// --- capabilities ------------------------------------------------------------

// A program holds Cap objects and never sees a handle. The channel to the stub
// is a module variable for the same reason: nothing that a program can reach
// takes a number and makes a capability of it.
let handleOf;
let channel;
const PERMISSIONS = { W: 1, LM: 2, C: 0x20, VMEM: 0x40, ASR: 1 << 16, X: 1 << 17, R: 1 << 18 };

// Capabilities that nobody dropped, by handle. This runs between turns of the event
// loop, so never in the middle of a request, and never in a program that does not
// wait for anything.
const lost = new FinalizationRegistry((handle) => release(handle));
const release = (handle) => channel.call({ op: P.DROP, name: "drop", args: [handle] });

export class Cap {
  #handle;
  static {
    handleOf = (c) => {
      if (!c.#handle) throw new TypeError("this capability was dropped");
      return c.#handle;
    };
  }
  constructor(key, w) {
    if (key !== channel?.key) throw new TypeError("capabilities come from system calls");
    [this.#handle, this.address, this.base, this.length] = w;
    /** Which of R W X C LM ASR VMEM it has. */
    this.permissions = Object.keys(PERMISSIONS).filter((k) => w[4] & PERMISSIONS[k]).join(" ");
    this.valid = (w[5] & 1) !== 0;
    this.sealed = (w[5] & 2) !== 0;
    Object.freeze(this);
    lost.register(this, this.#handle, this);
  }
  /** For a system call: the memory from `offset` on, with bounds if given a length. */
  at(offset, length) {
    return new Region(this, offset, length);
  }
  /** A new capability to part of the memory, with some of the permissions. */
  narrow(offset, length, permissions) {
    const mask = permissions === undefined ? WHOLE : permissions.split(/[ +]+/).filter(Boolean).reduce((m, p) => {
      if (!(p in PERMISSIONS)) throw new RangeError(`no permission ${p}`);
      return m | PERMISSIONS[p];
    }, 0);
    return channel.call({ op: P.NARROW, name: "narrow", args: [handleOf(this), offset, length, mask], cap: true });
  }
  read(offset, length) {
    const out = new Uint8Array(length);
    for (let done = 0; done < length; ) {
      const part = new Out(out.subarray(done, Math.min(length, done + CHUNK)), false);
      done += channel.copy(P.READ, this, offset + done, part);
    }
    return out;
  }
  write(offset, data) {
    const bytes = bytesOf(data);
    for (let done = 0; done < bytes.length; )
      done += channel.copy(P.WRITE, this, offset + done, bytes.subarray(done, done + CHUNK));
  }
  /** The capability stored at `offset`, which may turn out not to be valid. */
  load(offset) {
    return channel.call({ op: P.LOAD, name: "load", args: [handleOf(this), offset], cap: true });
  }
  /** Stores a capability, or an integer, as 8 bytes. */
  store(offset, value) {
    channel.call({ op: P.STORE, name: "store", args: [handleOf(this), offset, value] });
  }
  /** Forgets it. The memory stays mapped. */
  drop() {
    if (!this.#handle) return;
    lost.unregister(this);
    release(this.#handle);
    this.#handle = 0;
  }
  [Symbol.dispose ?? Symbol("dispose")]() {
    this.drop();
  }
}

// --- the channel -------------------------------------------------------------

class Channel {
  key = Symbol("channel");
  handlers = new Map();
  constructor(sab, control) {
    this.words = new Int32Array(sab);
    this.unsigned = new Uint32Array(sab);
    this.bytes = new Uint8Array(sab);
    this.control = new Int32Array(control);
  }

  /** Passes the turn to the guest, and sleeps until it comes back. */
  turn() {
    const w = this.words;
    Atomics.store(w, P.STATE, P.GUEST);
    Atomics.add(this.control, P.BELL, 1);
    Atomics.notify(this.control, P.BELL);
    // Not once: the notify() of the last reply can come after this request, if
    // the program was quick, and wake us too early.
    while (Atomics.load(w, P.STATE) === P.GUEST) Atomics.wait(w, P.STATE, P.GUEST);
  }

  /**
   * One request. `restart` says to repeat it if a signal interrupts it, `clip`
   * that its result counts the bytes in its output.
   */
  call({ op, nr = 0, name, args, cap = false, clip = false, restart = false }) {
    const w = this.words;
    for (;;) {
      const r = new Request(w, this.bytes);
      const flags = r.write(args);
      w[P.OP] = op;
      w[P.NR] = nr;
      w[P.FLAGS] = flags | (cap ? P.RETURNS_CAP : 0) | (clip ? P.CLIP : 0);
      // Whatever has been caught so far comes back with this request.
      // Except with a DROP, which leaves signals for the next one.
      if (op !== P.DROP) Atomics.store(w, P.SIGNAL, 0);
      this.turn();
      // Read everything now: handlers make requests too.
      const ret = w[P.RET];
      const caught = [w[P.PENDING], w[P.PENDING + 1]];
      if (ret >= 0 || ret < -4095) r.read(clip ? ret : Infinity);
      const got = cap && ret === 0 ? new Cap(this.key, this.unsigned.slice(P.CAP, P.CAP + 6)) : undefined;
      const again = this.deliver(caught);
      if (ret === -NOT_STARTED) continue;
      if (ret === -EINTR && restart && again) continue;
      if (ret < 0 && ret >= -4095) {
        const path = args.find((a) => typeof a === "string");
        throw new SysError(-ret, path === undefined || op !== P.SYSCALL ? name : `${name} ${JSON.stringify(path)}`);
      }
      return cap ? got : ret;
    }
  }
  /** Runs handlers. Returns whether all of them want calls restarted. */
  deliver(caught) {
    let again = true;
    for (let i = 0; i < 64; i++) {
      if (!((caught[i >> 5] >>> (i & 31)) & 1)) continue;
      const h = this.handlers.get(i + 1);
      if (!h) continue;
      again &&= h.restart;
      h.f(i + 1);
    }
    return again;
  }
  copy(op, cap, offset, data) {
    const len = data instanceof Out ? data.bytes.length : data.length;
    const n = this.call({
      op, name: op === P.READ ? "read of memory" : "write to memory",
      args: [handleOf(cap), offset, data, len], clip: op === P.READ,
    });
    if (n === 0) throw new SysError(ERRORS.EFAULT, "copy");
    return n;
  }
}

// --- what programs use -------------------------------------------------------

const O = {
  RDONLY: 0, WRONLY: 1, RDWR: 2, CREAT: 0o100, EXCL: 0o200, NOCTTY: 0o400, TRUNC: 0o1000, APPEND: 0o2000,
  NONBLOCK: 0o4000, DIRECTORY: 0o200000, NOFOLLOW: 0o400000, CLOEXEC: 0o2000000,
};
const S = { IFMT: 0o170000, IFSOCK: 0o140000, IFLNK: 0o120000, IFREG: 0o100000, IFBLK: 0o60000, IFDIR: 0o40000, IFCHR: 0o20000, IFIFO: 0o10000 };
const PROT = { NONE: 0, READ: 1, WRITE: 2, EXEC: 4, MAX: (x) => x << 16 };
const MAP = { SHARED: 1, PRIVATE: 2, FIXED: 0x10, ANONYMOUS: 0x20 };
const TYPES = { 1: "fifo", 2: "char", 4: "dir", 6: "block", 8: "file", 10: "link", 12: "socket" };
const FLAGS = { r: O.RDONLY, "r+": O.RDWR, w: O.WRONLY | O.CREAT | O.TRUNC, "w+": O.RDWR | O.CREAT | O.TRUNC, a: O.WRONLY | O.CREAT | O.APPEND, wx: O.WRONLY | O.CREAT | O.EXCL };

const nr = (name) => {
  if (!Object.hasOwn(SYSCALLS, name)) throw new RangeError(`no system call ${name}`);
  return SYSCALLS[name];
};
const raw = (name, args, how) => channel.call({ op: P.SYSCALL, nr: nr(name), name, args, ...how });
const signal = (s) => {
  const n = typeof s === "string" ? SIGNALS[s] : s;
  if (!Number.isInteger(n)) throw new RangeError(`no signal ${s}`);
  return n;
};
const timespec = (seconds) => {
  const t = new BigInt64Array(2);
  t[0] = BigInt(Math.floor(seconds));
  t[1] = BigInt(Math.floor((seconds - Math.floor(seconds)) * 1e9));
  return t;
};
const pointers = (list) => {
  const s = new Struct((list.length + 1) * 8, {}, false);
  s.fields = list.map((v, i) => [i * 8, String(v)]);
  return s;
};

export const sys = {
  /** Filled in when the process starts. */
  argv: [],
  env: {},
  errors: ERRORS,
  signals: SIGNALS,
  O, S, PROT, MAP, SysError, PageError, Cap,

  /**
   * Any system call, by name or number. Integers and strings pass as they are,
   * a BigInt as a 64-bit integer, bytes as a pointer to a copy, and a Cap or a
   * part of one as itself. See out(), inout() and struct() for the rest.
   */
  syscall: (name, ...args) =>
    channel.call({ op: P.SYSCALL, nr: typeof name === "number" ? name : nr(name), name: String(name), args }),
  /** The same, for the calls that return a pointer. */
  syscallCap: (name, ...args) => raw(name, args, { cap: true }),
  /** Memory for a call to fill in. */
  out: (view) => new Out(view, false),
  /** Memory for a call to read and fill in. */
  inout: (view) => new Out(view, true),
  /** A struct: its size or bytes, and what to point to, by offset. */
  struct: (size, fields = {}, { out = false } = {}) => new Struct(size, fields, out),

  // Files. Descriptors are closed on exec unless spawn() passes them on.
  open: (path, flags = "r", mode = 0o666) =>
    raw("openat", [AT_FDCWD, path, (typeof flags === "string" ? FLAGS[flags] : flags) | O.CLOEXEC, mode], { restart: true }),
  close: (fd) => void raw("close", [fd]),
  /** Up to `n` bytes, or into a view. Empty or 0 at the end of the file. */
  read(fd, into = CHUNK) {
    const own = typeof into === "number";
    const view = own ? new Uint8Array(Math.min(into, CHUNK)) : bytesOf(into).subarray(0, CHUNK);
    const n = raw("read", [fd, new Out(view, false), view.length], { clip: true, restart: true });
    return own ? view.subarray(0, n) : n;
  },
  /** One write(), of at most CHUNK bytes. Returns how many were written. */
  write(fd, data) {
    const b = bytesOf(data).subarray(0, CHUNK);
    return raw("write", [fd, b, b.length], { restart: true });
  },
  writeAll(fd, data) {
    const b = bytesOf(data);
    for (let at = 0; at < b.length; ) at += sys.write(fd, b.subarray(at));
  },
  pread(fd, n, offset) {
    const view = new Uint8Array(Math.min(n, CHUNK));
    return view.subarray(0, raw("pread64", [fd, new Out(view, false), view.length, BigInt(offset)], { clip: true, restart: true }));
  },
  pwrite(fd, data, offset) {
    const b = bytesOf(data).subarray(0, CHUNK);
    return raw("pwrite64", [fd, b, b.length, BigInt(offset)], { restart: true });
  },
  /** `whence`: 0 from the start, 1 from here, 2 from the end. Returns a Number. */
  lseek(fd, offset, whence = 0) {
    const at = new BigInt64Array(1);
    const o = BigInt.asUintN(64, BigInt(offset));
    raw("_llseek", [fd, Number(o >> 32n), Number(o & 0xffffffffn), new Out(at, false), whence]);
    return Number(at[0]);
  },
  ftruncate: (fd, size) => void raw("ftruncate64", [fd, BigInt(size)]),
  /** Closed on exec, both of them. */
  pipe() {
    const fds = new Int32Array(2);
    raw("pipe2", [new Out(fds, false), O.CLOEXEC]);
    return [...fds];
  },
  dup: (fd) => raw("fcntl64", [fd, 1030, 0]), // F_DUPFD_CLOEXEC
  dup2: (from, to) => (from === to ? raw("fcntl64", [from, 1, 0]) && to : raw("dup3", [from, to, 0])),
  stat: (path, { follow = true } = {}) => statx([AT_FDCWD, path, follow ? 0 : 0x100]),
  fstat: (fd) => statx([fd, "", 0x1000]),
  unlink: (path) => void raw("unlinkat", [AT_FDCWD, path, 0]),
  rmdir: (path) => void raw("unlinkat", [AT_FDCWD, path, 0x200]),
  mkdir: (path, mode = 0o777) => void raw("mkdirat", [AT_FDCWD, path, mode]),
  rename: (from, to) => void raw("renameat2", [AT_FDCWD, from, AT_FDCWD, to, 0]),
  symlink: (target, path) => void raw("symlinkat", [target, AT_FDCWD, path]),
  chmod: (path, mode) => void raw("fchmodat", [AT_FDCWD, path, mode]),
  readlink(path) {
    const b = new Uint8Array(4096);
    return decoder.decode(b.subarray(0, raw("readlinkat", [AT_FDCWD, path, new Out(b, false), b.length], { clip: true })));
  },
  chdir: (path) => void raw("chdir", [path]),
  getcwd() {
    const b = new Uint8Array(4096);
    return decoder.decode(b.subarray(0, raw("getcwd", [new Out(b, false), b.length], { clip: true }) - 1));
  },
  /** The names in a directory, with their types, without . and .. */
  readdir(path) {
    const fd = sys.open(path, O.RDONLY | O.DIRECTORY);
    const list = [];
    try {
      const b = new Uint8Array(32768);
      const v = new DataView(b.buffer);
      for (let n; (n = raw("getdents64", [fd, new Out(b, false), b.length], { clip: true })) > 0; )
        for (let at = 0; at < n; at += v.getUint16(at + 16, true)) {
          const name = decoder.decode(b.subarray(at + 19, b.indexOf(0, at + 19)));
          if (name !== "." && name !== "..") list.push({ name, type: TYPES[b[at + 18]] ?? "unknown", ino: Number(v.getBigUint64(at, true)) });
        }
    } finally {
      sys.close(fd);
    }
    return list;
  },
  /** Everything from here to the end. */
  readAll(fd) {
    const parts = [];
    for (let b; (b = sys.read(fd)).length; ) parts.push(b);
    const all = new Uint8Array(parts.reduce((n, b) => n + b.length, 0));
    parts.reduce((at, b) => (all.set(b, at), at + b.length), 0);
    return all;
  },
  readFile(path) {
    const fd = sys.open(path);
    try {
      return sys.readAll(fd);
    } finally {
      sys.close(fd);
    }
  },
  writeFile(path, data, mode) {
    const fd = sys.open(path, "w", mode);
    try {
      sys.writeAll(fd, data);
    } finally {
      sys.close(fd);
    }
  },
  text: (bytes) => decoder.decode(bytes),
  isatty(fd) {
    try {
      raw("ioctl", [fd, 0x5401, new Out(new Uint8Array(64), false)]); // TCGETS
      return true;
    } catch {
      return false;
    }
  },
  /** `fds` is [[fd, "in" | "out" | "inout"]...]; `timeout` in seconds, or forever. */
  poll(fds, timeout) {
    const events = { in: 1, out: 4, inout: 5 };
    const v = new DataView(new ArrayBuffer(8 * fds.length));
    fds.forEach(([fd, what], i) => (v.setInt32(8 * i, fd, true), v.setInt16(8 * i + 4, events[what], true)));
    raw("ppoll_time64", [new Out(v, true), fds.length, timeout === undefined ? 0 : timespec(timeout), 0, 8]);
    return fds.map(([fd], i) => {
      const r = v.getInt16(8 * i + 6, true);
      return { fd, in: (r & 1) !== 0, out: (r & 4) !== 0, error: (r & 8) !== 0, hangup: (r & 16) !== 0 };
    });
  },

  // Processes.
  getpid: () => raw("getpid", []),
  getppid: () => raw("getppid", []),
  /** Never returns. */
  exit: (code = 0) => raw("exit_group", [code]),
  kill: (pid, sig) => void raw("kill", [pid, signal(sig)]),
  /**
   * Starts a program and returns its pid. `fds` says which of our descriptors
   * become its 0, 1, 2 and so on, as an array or an object; it has no others.
   * `pgroup` is a process group to join, or 0 for a new one.
   */
  spawn(path, argv = [path], { env = sys.env, fds = [0, 1, 2], pgroup = -1 } = {}) {
    const wanted = Object.entries(fds).filter(([, from]) => from !== undefined).map(([to, from]) => [Number(to), from]);
    // A source may be the target of another: move those out of the way first.
    const targets = new Set(wanted.map(([to]) => to));
    const actions = [];
    const spare = new Map();
    for (const [to, from] of wanted)
      if (to !== from && targets.has(from) && !spare.has(from)) {
        spare.set(from, 900 + spare.size);
        actions.push(0, spare.get(from), from);
      }
    for (const [to, from] of wanted) actions.push(0, to, spare.get(from) ?? from);
    for (const fd of spare.values()) actions.push(1, fd, 0);
    // The rest of ours are closed on exec, except any of 0 to 2 not mentioned.
    for (const fd of [0, 1, 2]) if (!targets.has(fd)) actions.push(1, fd, 0);
    const vars = Object.entries(env).map(([k, v]) => `${k}=${v}`);
    return channel.call({
      op: P.SPAWN, name: `spawn ${path}`,
      args: [find(path), pointers(argv), pointers(vars), new Int32Array(actions), actions.length / 3, pgroup],
    });
  },
  /** Replaces this process, worker and all. Returns only by throwing. */
  exec: (path, argv = [path], { env = sys.env } = {}) =>
    raw("execve", [find(path), pointers(argv), pointers(Object.entries(env).map(([k, v]) => `${k}=${v}`))]),
  /**
   * Waits for a child, or any. Returns { pid, code, signal, stopped }, or
   * undefined if `nohang` and there is none yet.
   */
  wait(pid = -1, { nohang = false, untraced = false } = {}) {
    const info = new Int32Array(32);
    raw("waitid", [pid === -1 ? 0 : 1, pid === -1 ? 0 : pid, new Out(info, false), 4 | (nohang ? 1 : 0) | (untraced ? 2 : 0), 0], { restart: true });
    const [code, child, status] = [info[2], info[4], info[6]];
    if (child === 0) return undefined;
    const name = signalNames.get(status) ?? status;
    return { pid: child, code: code === 1 ? status : undefined, signal: code === 2 || code === 3 ? name : undefined, stopped: code === 5 ? name : undefined };
  },

  // Signals. A handler runs when the program makes a call or checks for them.
  /** `what` is "default", "ignore" or a function. */
  signal(sig, what, { restart = true } = {}) {
    const n = signal(sig);
    const how = what === "default" ? 0 : what === "ignore" ? 1 : 2;
    if (how === 2 && typeof what !== "function") throw new TypeError("a handler is a function");
    // Before the kernel can deliver one.
    if (how === 2) channel.handlers.set(n, { f: what, restart });
    channel.call({ op: P.SIGACTION, name: "sigaction", args: [n, how] });
    if (how !== 2) channel.handlers.delete(n);
  },
  /** Runs the handlers of signals caught so far. Costs nothing if there are none. */
  checkSignals() {
    if (Atomics.load(channel.words, P.SIGNAL)) channel.call({ op: P.POLL, name: "poll", args: [] });
  },
  signalName: (n) => signalNames.get(n) ?? String(n),

  // Time, in seconds.
  sleep(seconds) {
    // Until a set time, so that handlers in between do not make it longer.
    raw("clock_nanosleep_time64", [1, 1, timespec(sys.now(1) + seconds), 0], { restart: true });
  },
  now(clock = 0) {
    const t = new BigInt64Array(2);
    raw("clock_gettime64", [clock, new Out(t, false)]);
    return Number(t[0]) + Number(t[1]) / 1e9;
  },

  // Memory outside this worker, in the process that Linux sees.
  /** Returns a Cap. `at` is one that covers the pages to replace, for MAP.FIXED. */
  mmap: (length, prot = PROT.READ | PROT.WRITE, flags = MAP.PRIVATE | MAP.ANONYMOUS, fd = -1, page = 0, at = 0) =>
    raw("mmap2", [at, length, prot, flags, fd, page], { cap: true }),
  munmap(cap, offset = 0, length = cap.length) {
    raw("munmap", [new Region(cap, offset), length]);
  },
};

function statx(where) {
  const b = new Uint8Array(256);
  raw("statx", [...where, 0x7ff, new Out(b, false)]);
  const v = new DataView(b.buffer);
  const time = (at) => Number(v.getBigInt64(at, true)) + v.getUint32(at + 8, true) / 1e9;
  const mode = v.getUint16(28, true);
  return {
    mode, nlink: v.getUint32(16, true), uid: v.getUint32(20, true), gid: v.getUint32(24, true),
    ino: Number(v.getBigUint64(32, true)), size: Number(v.getBigUint64(40, true)), blocks: Number(v.getBigUint64(48, true)),
    atime: time(64), ctime: time(96), mtime: time(112), dev: [v.getUint32(136, true), v.getUint32(140, true)],
    isFile: (mode & S.IFMT) === S.IFREG, isDirectory: (mode & S.IFMT) === S.IFDIR,
  };
}

// --- the page ----------------------------------------------------------------

const PAGEIOC_CALL = 0x5000; // drivers/misc/jarvis-page.c
const inPage = (name) => (name.startsWith("/") ? name : `/page/${name}`);
const awaited = new Map();
let asked = 0;

/** What the page around the machine offers, beyond files and commands. */
sys.page = {
  /**
   * Calls a function of the page and returns its result. Both are passed as JSON.
   * `name` is that of its command under /page. A signal does not end the wait: its
   * handler runs, and then it goes on.
   */
  call(name, ...args) {
    const path = inPage(name);
    const file = sys.open(path);
    let fd;
    try {
      fd = raw("ioctl", [file, PAGEIOC_CALL, 0]);
    } catch (e) {
      throw e.code === "ENOTTY" ? new TypeError(`${path} is not a command`) : e;
    } finally {
      sys.close(file);
    }
    try {
      const json = encoder.encode(JSON.stringify(args));
      const message = new Uint8Array(5 + json.length);
      message[0] = P.CALL.charCodeAt(0);
      new DataView(message.buffer).setUint32(1, json.length, true);
      message.set(json, 5);
      sys.writeAll(fd, message);
      const answer = decoder.decode(sys.readAll(fd));
      const value = answer.length > 1 ? JSON.parse(answer.slice(1)) : undefined;
      if (answer[0] === P.THROWN) throw new PageError(value);
      return value;
    } finally {
      sys.close(fd);
    }
  },
  /** An object of the page's, from a file that it offers with object(). */
  async take(name) {
    const fd = sys.open(inPage(name));
    try {
      const ticket = sys.text(sys.readAll(fd));
      const n = ++asked;
      return await new Promise((done, fail) => {
        awaited.set(n, { done, fail });
        toParent({ type: "take", n, ticket });
      });
    } finally {
      sys.close(fd);
    }
  },
};
/** The answer to a take(). */
export function given({ n, value, error }) {
  const { done, fail } = awaited.get(n);
  awaited.delete(n);
  if (error === undefined) done(value);
  else fail(new PageError({ name: "PageError", message: error }));
}

/** Looks a program up in PATH, as a shell does. */
function find(path) {
  if (path.includes("/")) return path;
  for (const dir of (sys.env.PATH ?? "/bin").split(":"))
    try {
      raw("faccessat", [AT_FDCWD, `${dir}/${path}`, 1]);
      return `${dir}/${path}`;
    } catch (e) {
      if (!(e instanceof SysError)) throw e;
    }
  throw new SysError(ERRORS.ENOENT, path);
}

/** Connects `sys` to the stub, whose greeting is in the buffer already. */
export function connect(sab, control) {
  channel = new Channel(sab, control);
  const w = channel.words;
  const strings = decoder.decode(channel.bytes.slice(w[P.OUT_OFF], w[P.OUT_OFF] + w[P.OUT_LEN])).split("\0");
  strings.pop();
  const argc = w[P.ARGS + 1];
  sys.argv = strings.slice(0, argc);
  sys.env = Object.fromEntries(strings.slice(argc).map((s) => [s.slice(0, s.indexOf("=")), s.slice(s.indexOf("=") + 1)]));
  return sys;
}
