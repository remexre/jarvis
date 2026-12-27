// A 9P2000.L server for file systems written in JavaScript, made for Linux's 9p
// client. crates/9p is the one for directories of the host, and this one answers
// alike. docs/browser-files.md.
//
// A file system is an object with these methods. They may return promises, and
// throw an Errno or anything else, which is an I/O error. Nodes are its own objects.
// Names are strings with a character for each byte: see `text` and `bytes`.
//
//   root                               the node of the top directory
//   stat(node)                         { ino, mode, uid, gid, nlink, rdev, size, atime, mtime, ctime }
//                                      with the times as [seconds, nanoseconds]
//   lookup(dir, name)                  a node
//   list(dir)                          [{ name, ino, mode }]
//   create(dir, name, { mode, uid, gid, rdev, target })   a node: anything, by the mode
//   link(node, dir, name)
//   rename(dir, name, toDir, toName)
//   remove(dir, name, isDirectory)
//   readlink(node)
//   read(node, buffer, at)             how many bytes
//   write(node, bytes, at)             how many bytes
//   set(node, changes)                 some of mode, uid, gid, size, atime, mtime
//   sync(node)                         until it would survive a power cut
//   statfs()                           { blockSize, blocks, free, files }
//   hold(node), drop(node)             the client has a use for it, and no longer has
//   open(node), release(node)          if there: a file is opened, and closed again

export const E = { PERM: 1, NOENT: 2, IO: 5, BADF: 9, ACCES: 13, BUSY: 16, EXIST: 17, XDEV: 18, NOTDIR: 20, ISDIR: 21, INVAL: 22, FBIG: 27, NOSPC: 28, ROFS: 30, NAMETOOLONG: 36, NOTEMPTY: 39, OPNOTSUPP: 95 };
/** A Linux error: `new Errno("NOENT")`. */
export class Errno extends Error {
  constructor(name) {
    super(`E${name}`);
    this.number = E[name];
  }
}

export const S = { FMT: 0o170000, SOCK: 0o140000, LNK: 0o120000, REG: 0o100000, BLK: 0o060000, DIR: 0o040000, CHR: 0o020000, FIFO: 0o010000 };
export const isDir = (mode) => (mode & S.FMT) === S.DIR;

/** Bytes as a string with a character for each. */
export function text(bytes) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 4096) s += String.fromCharCode(...bytes.subarray(i, i + 4096));
  return s;
}
/** And back. */
export function bytes(s) {
  const b = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) b[i] = s.charCodeAt(i);
  return b;
}

const MSIZE = 1 << 20;
const READ_HEADER = 11;
const [ACCESS, EXCL, TRUNC, APPEND] = [3, 0o200, 0o1000, 0o2000];
const AT_REMOVEDIR = 0x200;
const NOBODY = 0xffffffff;

class Reader {
  constructor(message) {
    this.view = new DataView(message.buffer, message.byteOffset, message.byteLength);
    this.message = message;
    this.at = 7;
  }
  #skip(n) {
    const at = this.at;
    if (at + n > this.message.length) throw new Errno("INVAL");
    this.at += n;
    return at;
  }
  u8 = () => this.view.getUint8(this.#skip(1));
  u16 = () => this.view.getUint16(this.#skip(2), true);
  u32 = () => this.view.getUint32(this.#skip(4), true);
  /** File offsets and times. What a double cannot hold is no file here. */
  u64() {
    const n = this.view.getBigInt64(this.#skip(8), true);
    if (n > Number.MAX_SAFE_INTEGER || n < Number.MIN_SAFE_INTEGER) throw new Errno("FBIG");
    return Number(n);
  }
  bytes(n) {
    const at = this.#skip(n);
    return this.message.subarray(at, at + n);
  }
  string() {
    return text(this.bytes(this.u16()));
  }
  /** A single step: nothing that leads elsewhere. */
  name() {
    const s = this.string();
    if (s === "" || s === "." || s === ".." || /[/\0]/.test(s)) throw new Errno("INVAL");
    if (s.length > 255) throw new Errno("NAMETOOLONG");
    return s;
  }
}

class Writer {
  constructor(kind, tag, room = 512) {
    this.message = new Uint8Array(room);
    this.view = new DataView(this.message.buffer);
    this.at = 4;
    this.u8(kind).u16(tag);
  }
  #room(n) {
    if (this.at + n > this.message.length) {
      const more = new Uint8Array(2 * (this.at + n));
      more.set(this.message);
      this.message = more;
      this.view = new DataView(more.buffer);
    }
    const at = this.at;
    this.at += n;
    return at;
  }
  // `#room` first: it may move the message.
  u8(v) {
    const at = this.#room(1);
    this.view.setUint8(at, v);
    return this;
  }
  u16(v) {
    const at = this.#room(2);
    this.view.setUint16(at, v, true);
    return this;
  }
  u32(v) {
    const at = this.#room(4);
    this.view.setUint32(at, v, true);
    return this;
  }
  u64(v) {
    const at = this.#room(8);
    this.view.setBigUint64(at, BigInt.asUintN(64, BigInt(Math.trunc(v))), true);
    return this;
  }
  bytes(b) {
    const at = this.#room(b.length);
    this.message.set(b, at);
    return this;
  }
  string(s) {
    return this.u16(s.length).bytes(bytes(s));
  }
  qid({ ino, mode }) {
    const kind = isDir(mode) ? 0x80 : (mode & S.FMT) === S.LNK ? 2 : 0;
    return this.u8(kind).u32(1).u64(ino); // always the same version: see crates/9p
  }
  finish() {
    this.view.setUint32(0, this.at, true);
    return this.message.subarray(0, this.at);
  }
}

const MESSAGES = {
  8: "statfs", 12: "lopen", 14: "lcreate", 16: "symlink", 18: "mknod", 22: "readlink", 24: "getattr", 26: "setattr",
  40: "readdir", 50: "fsync", 52: "lock", 54: "getlock", 70: "link", 72: "mkdir", 74: "renameat", 76: "unlinkat",
  100: "version", 104: "attach", 108: "flush", 110: "walk", 116: "read", 118: "write", 120: "clunk",
};
const CHANGES = new Set(["lcreate", "symlink", "mknod", "setattr", "link", "mkdir", "renameat", "unlinkat", "write"]);

/** One client's view of a file system. `handle` one message at a time. */
export class Server {
  #fs;
  #readOnly;
  #msize = MSIZE;
  /** By number: { node, uid, flags, list }. `flags` once it is open, `list` for a directory. */
  #fids = new Map();

  constructor(fs, { readOnly = false } = {}) {
    this.#fs = fs;
    this.#readOnly = readOnly;
  }

  async handle(message) {
    const [kind, tag] = [message[4], message[5] | (message[6] << 8)];
    const name = MESSAGES[kind];
    try {
      if (!name) throw new Errno("OPNOTSUPP"); // extended attributes among them
      if (this.#readOnly && CHANGES.has(name)) throw new Errno("ROFS");
      const w = new Writer(kind + 1, tag, name === "read" || name === "readdir" ? READ_HEADER + 4096 : undefined);
      await this[name](new Reader(message), w);
      return w.finish();
    } catch (e) {
      if (!(e instanceof Errno)) console.error("jarvis: files:", e);
      return new Writer(7, tag).u32(e.number ?? E.IO).finish();
    }
  }

  #fid(n) {
    const f = this.#fids.get(n);
    if (!f) throw new Errno("BADF");
    return f;
  }
  #add(n, fid) {
    if (this.#fids.has(n)) throw new Errno("BADF");
    this.#fs.hold(fid.node);
    this.#fids.set(n, fid);
  }
  async #remove(n) {
    const { node, flags } = this.#fid(n);
    this.#fids.delete(n);
    if (flags !== undefined) await this.#fs.release?.(node);
    await this.#fs.drop(node);
  }
  /** The end: whatever was open is not any more. */
  async close() {
    for (const n of [...this.#fids.keys()]) await this.#remove(n);
  }
  async #qid(w, node) {
    w.qid(await this.#fs.stat(node));
  }
  async #opened(w, node) {
    await this.#qid(w, node);
    w.u32(this.#msize - READ_HEADER - 13); // Twrite has the larger header
  }

  async version(r, w) {
    await this.close();
    this.#msize = Math.min(r.u32(), MSIZE);
    w.u32(this.#msize).string(r.string() === "9P2000.L" && this.#msize >= 4096 ? "9P2000.L" : "unknown");
  }
  async attach(r, w) {
    const n = r.u32();
    r.u32();
    r.string();
    r.string();
    const uid = r.u32();
    this.#add(n, { node: this.#fs.root, uid: uid === NOBODY ? 0 : uid });
    await this.#qid(w, this.#fs.root);
  }
  /** Messages are answered in order, so there is never one to flush. */
  flush() {}
  async walk(r, w) {
    const [from, to, names] = [r.u32(), r.u32(), r.u16()];
    const f = this.#fid(from);
    let { node } = f;
    const found = [];
    for (let i = 0; i < names; i++) {
      const name = r.name();
      try {
        node = await this.#fs.lookup(node, name);
        found.push(await this.#fs.stat(node));
      } catch (e) {
        if (!i) throw e;
        break; // as far as it went, and no new fid
      }
    }
    if (found.length === names) {
      this.#fs.hold(node); // in case it is only `from` that keeps it
      if (to === from) await this.#remove(from);
      this.#add(to, { node, uid: f.uid });
      await this.#fs.drop(node);
    }
    w.u16(found.length);
    for (const s of found) w.qid(s);
  }
  clunk(r) {
    return this.#remove(r.u32());
  }

  async getattr(r, w) {
    const s = await this.#fs.stat(this.#fid(r.u32()).node);
    w.u64(0x7ff).qid(s).u32(s.mode).u32(s.uid).u32(s.gid).u64(s.nlink).u64(s.rdev).u64(s.size);
    w.u64(4096).u64(s.blocks ?? Math.ceil(s.size / 512));
    for (const [sec, nsec] of [s.atime, s.mtime, s.ctime]) w.u64(sec).u64(nsec);
    w.u64(0).u64(0).u64(0).u64(0); // birth time, generation and data version: none
  }
  async setattr(r) {
    const [f, valid, mode, uid, gid, size] = [this.#fid(r.u32()), r.u32(), r.u32(), r.u32(), r.u32(), r.u64()];
    const [atime, mtime] = [0, 1].map(() => [r.u64(), r.u64()]);
    const has = (bit) => valid & bit;
    const c = {};
    if (has(1)) c.mode = mode & 0o7777;
    if (has(2)) c.uid = uid;
    if (has(4)) c.gid = gid;
    if (has(8)) c.size = size;
    if (has(0x10)) c.atime = has(0x80) ? atime : now();
    if (has(0x20)) c.mtime = has(0x100) ? mtime : now();
    await this.#fs.set(f.node, c);
  }
  async readlink(r, w) {
    w.string(await this.#fs.readlink(this.#fid(r.u32()).node));
  }
  async statfs(r, w) {
    this.#fid(r.u32());
    const s = await this.#fs.statfs();
    w.u32(0x01021997).u32(s.blockSize).u64(s.blocks).u64(s.free).u64(s.free).u64(s.files).u64(1e9).u64(0).u32(255);
  }

  async #open(node, flags) {
    const [{ mode }, writes] = [await this.#fs.stat(node), (flags & ACCESS) !== 0];
    if (this.#readOnly && (writes || flags & TRUNC)) throw new Errno("ROFS");
    if (isDir(mode) && writes) throw new Errno("ISDIR");
    if (!isDir(mode) && (mode & S.FMT) !== S.REG) throw new Errno("ACCES");
    if (flags & TRUNC && !isDir(mode)) await this.#fs.set(node, { size: 0 });
    await this.#fs.open?.(node);
    return isDir(mode) ? { flags, list: [] } : { flags };
  }
  async lopen(r, w) {
    const [f, flags] = [this.#fid(r.u32()), r.u32()];
    Object.assign(f, await this.#open(f.node, flags));
    await this.#opened(w, f.node);
  }
  async lcreate(r, w) {
    const [n, name, flags, mode, gid] = [r.u32(), r.name(), r.u32(), r.u32(), r.u32()];
    const f = this.#fid(n);
    const next = { uid: f.uid };
    try {
      next.node = await this.#fs.create(f.node, name, { mode: S.REG | (mode & 0o7777), uid: f.uid, gid });
      next.flags = flags;
      await this.#fs.open?.(next.node);
    } catch (e) {
      if (e.number !== E.EXIST || flags & EXCL) throw e;
      next.node = await this.#fs.lookup(f.node, name);
      Object.assign(next, await this.#open(next.node, flags));
    }
    this.#fs.hold(next.node);
    this.#fids.set(n, next);
    await this.#fs.drop(f.node);
    await this.#opened(w, next.node);
  }
  async read(r, w) {
    const [f, at, count] = [this.#fid(r.u32()), r.u64(), r.u32()];
    if (f.flags === undefined || f.list || (f.flags & ACCESS) === 1) throw new Errno("BADF");
    const room = Math.min(count, this.#msize - READ_HEADER);
    const start = w.u32(0).at;
    w.bytes(new Uint8Array(room));
    const got = await this.#fs.read(f.node, w.message.subarray(start, start + room), at);
    w.view.setUint32(start - 4, got, true);
    w.at = start + got;
  }
  async write(r, w) {
    const [f, at, count] = [this.#fid(r.u32()), r.u64(), r.u32()];
    if (f.flags === undefined || !(f.flags & ACCESS)) throw new Errno("BADF");
    w.u32(await this.#fs.write(f.node, r.bytes(count), f.flags & APPEND ? (await this.#fs.stat(f.node)).size : at));
  }
  async fsync(r) {
    await this.#fs.sync(this.#fid(r.u32()).node);
  }
  async readdir(r, w) {
    const [f, from, count] = [this.#fid(r.u32()), r.u64(), r.u32()];
    if (!f.list) throw new Errno("BADF");
    if (from === 0) {
      const { ino, mode } = await this.#fs.stat(f.node);
      f.list = [{ name: ".", ino, mode }, { name: "..", ino, mode }, ...(await this.#fs.list(f.node))];
    }
    const start = w.u32(0).at;
    const end = start + Math.min(count, this.#msize - READ_HEADER);
    for (let i = from; i < f.list.length; i++) {
      const e = f.list[i];
      if (w.at + 13 + 8 + 1 + 2 + e.name.length > end) break;
      w.qid(e).u64(i + 1).u8((e.mode & S.FMT) >> 12).string(e.name);
    }
    w.view.setUint32(start - 4, w.at - start, true);
  }

  async #create(w, n, name, attributes) {
    const f = this.#fid(n);
    await this.#qid(w, await this.#fs.create(f.node, name, { uid: f.uid, ...attributes }));
  }
  mkdir(r, w) {
    const [n, name, mode, gid] = [r.u32(), r.name(), r.u32(), r.u32()];
    return this.#create(w, n, name, { mode: S.DIR | (mode & 0o7777), gid });
  }
  symlink(r, w) {
    const [n, name, target, gid] = [r.u32(), r.name(), r.string(), r.u32()];
    return this.#create(w, n, name, { mode: S.LNK | 0o777, target, gid });
  }
  mknod(r, w) {
    const [n, name, mode, major, minor, gid] = [r.u32(), r.name(), r.u32(), r.u32(), r.u32(), r.u32()];
    if (![0, S.REG, S.FIFO, S.SOCK, S.CHR, S.BLK].includes(mode & S.FMT)) throw new Errno("INVAL");
    // As new_encode_dev() has it.
    const rdev = ((minor & 0xff) | (major << 8) | ((minor & ~0xff) << 12)) >>> 0;
    return this.#create(w, n, name, { mode: mode & S.FMT ? mode & (S.FMT | 0o7777) : S.REG | mode, rdev, gid });
  }
  async link(r) {
    const [dir, f, name] = [this.#fid(r.u32()), this.#fid(r.u32()), r.name()];
    await this.#fs.link(f.node, dir.node, name);
  }
  async renameat(r) {
    const [from, name, to, newName] = [this.#fid(r.u32()), r.name(), this.#fid(r.u32()), r.name()];
    await this.#fs.rename(from.node, name, to.node, newName);
  }
  async unlinkat(r) {
    const [dir, name, flags] = [this.#fid(r.u32()), r.name(), r.u32()];
    await this.#fs.remove(dir.node, name, (flags & AT_REMOVEDIR) !== 0);
  }
  /** The guest's kernel keeps its own locks, and there is nobody else. */
  lock(r, w) {
    this.#fid(r.u32());
    w.u8(0);
  }
  getlock(r, w) {
    this.#fid(r.u32());
    r.u8();
    w.u8(2).bytes(r.message.subarray(r.at)); // F_UNLCK
  }
}

/** The time now, as [seconds, nanoseconds]. */
export function now() {
  const ms = performance.timeOrigin + performance.now();
  return [Math.floor(ms / 1000), Math.floor((ms % 1000) * 1e6)];
}
