// A file system in three random-access files, as a browser gives a page in its
// private storage. It keeps all that Linux wants of files, which those do not, and
// it is quick: opening a file of the browser takes milliseconds, so there are only
// these three. docs/browser-files.md.
//
//   data   the contents of files, in blocks
//   log.0  everything else, as a log of changes that starts with a snapshot
//   log.1  the same. The one with the higher generation counts
//
// Everything but contents is in memory too. A change is in the log before it is
// answered, so a page that goes away loses nothing that a program was told is
// written. For power cuts, `flush` writes contents before the log that refers to
// them, and blocks that are freed are not used again before that.
//
// A file here is { read(buffer, {at}), write(bytes, {at}), getSize(), truncate(size),
// flush(), close() }, as a FileSystemSyncAccessHandle.
import { bytes, E, Errno, isDir, now, S, text } from "./p9.js";

const BLOCK = 4096;
const MAGIC = "jarvis files 1";
const FRAME = 8; // a length and a checksum
const ROOT = 1;
/** Blocks that wait for a flush before they are used again, before it is done early. */
const LIMBO = 16384;
/** Where a file's size ends, so that sums of offsets are exact. */
const MAX_SIZE = 2 ** 43;

const CRC = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let k = 0; k < 8; k++) n = n & 1 ? (n >>> 1) ^ 0xedb88320 : n >>> 1;
  return n;
});
function crc32(b, crc) {
  crc = ~crc;
  for (let i = 0; i < b.length; i++) crc = (crc >>> 8) ^ CRC[(crc ^ b[i]) & 0xff];
  return ~crc >>> 0;
}

/** Whether a write failed because there is no space left, by any browser's name for it. */
const isFull = (e) => e.number === E.NOSPC || /quota|space/i.test(`${e?.name} ${e?.code} ${e?.message}`);

/** Which blocks are in use: a byte for each. */
class Blocks {
  #used = new Uint8Array(1024);
  /** All after this one are free. */
  end = 0;
  /** How many are free before that. */
  holes = 0;
  #from = 0;

  take(start, count) {
    if (start + count > this.#used.length) {
      const more = new Uint8Array(2 * (start + count));
      more.set(this.#used);
      this.#used = more;
    }
    if (this.#used.subarray(start, start + count).includes(1)) throw new Error("two files share a block");
    this.#used.fill(1, start, start + count);
    if (start >= this.end) {
      this.holes += start - this.end;
      this.end = start + count;
    } else this.holes -= count;
  }
  give(start, count) {
    this.#used.fill(0, start, start + count);
    this.holes += count;
    if (start + count === this.end) {
      const end = this.#used.subarray(0, start).lastIndexOf(1) + 1;
      this.holes -= this.end - end;
      this.end = end;
    }
  }
  /**
   * Finds up to `count` blocks in a row and takes them: after `hint` if they are free,
   * and else only as many as were asked for. When there is `little` space left, any
   * hole will do, and all of them come first.
   */
  find(count, hint, little) {
    const run = (at) => {
      let n = 0;
      while (n < count && (at + n >= this.#used.length || !this.#used[at + n]) && !(little && this.holes && at + n >= this.end)) n++;
      return n;
    };
    let [start, n] = [hint, run(hint)];
    if (!n && this.holes >= (little ? 1 : count)) {
      // One look at the holes for one that is large enough, and then the end.
      for (const [from, to] of [[this.#from, this.end], [0, this.#from]]) {
        for (let at = from; !n && at < to; ) {
          start = this.#used.indexOf(0, at);
          if (start < 0 || start >= to) break;
          const m = run(start);
          if (m === count || little) n = m;
          else at = start + m;
        }
        if (n) break;
      }
    }
    if (!n) [start, n] = [this.end, count];
    this.take(start, n);
    this.#from = start + n;
    return [start, n];
  }
}

export class Store {
  #data;
  #logs;
  #nodes = new Map();
  #next = ROOT + 1;
  #blocks = new Blocks();
  #limbo = [];
  #limboSize = 0;
  #which = 0; // the log in use
  #generation = 0;
  #end = 0; // of it
  #room = 0; // its file's size
  #snapshot = 0; // how long it was at the start
  #ops = []; // changes for the next frame
  #lazy = new Set(); // nodes whose times are not in the log
  #dirty = false; // whether there is something to flush
  #free = 2 ** 40; // what the browser would still give
  #little = false; // whether that is so little that every hole counts

  /** The log's file grows by this much at a time, and is never shorter. */
  #step;
  /** What stays free in the log for removing files when there is no more space. */
  #spare;

  /** @param {{data, logs: [any, any]}} files */
  constructor({ data, logs }, { logStep = 1 << 20 } = {}) {
    [this.#step, this.#spare] = [logStep, Math.max(logStep >> 3, 4096)]; // removing one takes less than that
    this.#data = data;
    this.#logs = logs;
    const found = logs.map((l) => this.#header(l));
    if (found.some(Boolean)) {
      this.#which = (found[1]?.generation ?? -1) > (found[0]?.generation ?? -1) ? 1 : 0;
      this.#load(found[this.#which]);
    } else {
      // Nothing yet, or a page that went away while it made the first log. Do not take
      // anything else that cannot be read for nothing.
      if (logs[1].getSize() || data.getSize()) throw new Error("the stored files are damaged: neither log can be read");
      this.#node({ mode: S.DIR | 0o755, uid: 0, gid: 0 }, ROOT);
    }
    this.root = this.#nodes.get(ROOT);
    if (!this.#compact() && !this.#generation) throw new Errno("NOSPC");
  }

  // The log. A frame is a length, a checksum and a list of changes in JSON, with a
  // byte for each character. The checksum starts from the generation and where the
  // frame is, so that what an older log left behind does not count.

  #frame(log, at, generation) {
    const head = new Uint8Array(FRAME);
    if (log.read(head, { at }) < FRAME) return;
    const [length, crc] = new Uint32Array(head.buffer);
    if (!length || at + FRAME + length > log.getSize()) return;
    const body = new Uint8Array(length);
    log.read(body, { at: at + FRAME });
    if (generation === undefined) {
      // The first one says what generation it is. Take its word, and then check.
      generation = Number(/^\["jarvis files 1",(\d+)/.exec(text(body.subarray(0, 40)))?.[1]);
      if (!generation) return;
    }
    if (crc32(body, (generation * 31 + at) >>> 0) !== crc) return;
    return { ops: JSON.parse(text(body)), generation, end: at + FRAME + length };
  }
  #header(log) {
    return this.#frame(log, 0);
  }
  #encode(ops, generation, at) {
    const body = bytes(JSON.stringify(ops));
    const frame = new Uint8Array(FRAME + body.length);
    frame.set(body, FRAME);
    new Uint32Array(frame.buffer, 0, 2).set([body.length, crc32(body, (generation * 31 + at) >>> 0)]);
    return frame;
  }

  #load(first) {
    const log = this.#logs[this.#which];
    [this.#generation, this.#room, this.#snapshot] = [first.generation, log.getSize(), first.end];
    for (let f = first; f; f = this.#frame(log, f.end, first.generation)) {
      for (const op of f === first ? f.ops[2] : f.ops) this.#replay(op);
      this.#end = f.end;
    }
    // Whatever had no name left was open when the page went away.
    for (const n of [...this.#nodes.values()]) if (!n.nlink) this.#nodes.delete(n.ino);
    for (const n of this.#nodes.values()) {
      this.#next = Math.max(this.#next, n.ino + 1);
      for (const x of n.extents) this.#blocks.take(x.start, x.count);
      for (const [name, ino] of n.entries ?? []) if (!this.#nodes.has(ino)) throw new Error(`the stored files are damaged: ${name} is missing`);
    }
    if (!this.#nodes.has(ROOT)) throw new Error("the stored files are damaged: there is no top directory");
  }
  #replay([op, ...a]) {
    const node = this.#nodes.get(a[0]);
    if (op === "node") {
      const [ino, mode, uid, gid, nlink, size, atime, mtime, ctime, rdev, target, extents] = a;
      const at = [];
      for (let i = 0; i < extents?.length; i += 3) at.push({ at: extents[i], start: extents[i + 1], count: extents[i + 2] });
      const entries = node?.entries ?? (isDir(mode) ? new Map() : undefined);
      this.#nodes.set(ino, { ino, mode, uid, gid, nlink, size, atime, mtime, ctime, rdev, target, extents: extents ? at : (node?.extents ?? []), entries, refs: 0 });
    } else if (op === "gone") this.#nodes.delete(a[0]);
    else if (op === "name") node.entries.set(a[1], a[2]);
    else if (op === "unname") node.entries.delete(a[1]);
    else if (op === "grow") addExtent(node.extents, { at: a[1], start: a[2], count: a[3] });
    else if (op === "cut") cutExtents(node.extents, a[1]);
    else throw new Error(`the stored files are of a newer version: ${op}`);
  }
  /** Everything about a node but the names in it. The extents only if asked. */
  #describe(n, extents) {
    return ["node", n.ino, n.mode, n.uid, n.gid, n.nlink, n.size, n.atime, n.mtime, n.ctime, n.rdev, n.target, ...(extents ? [n.extents.flatMap((x) => [x.at, x.start, x.count])] : [])];
  }

  /** Sees that the log has room for a change, before it is made. */
  #reserve(size, spare = this.#spare) {
    const need = () => this.#end + size + spare;
    if (need() <= this.#room) return;
    if (this.#end > this.#step && this.#end > 4 * this.#snapshot && this.#compact() && need() <= this.#room) return;
    try {
      // Both, so that there is always somewhere to start anew.
      this.#room = this.#resize(Math.ceil(need() / this.#step) * this.#step);
    } catch (e) {
      if (!isFull(e)) throw e;
      this.flush(); // which gives back what was freed at the end of the data
      if (!this.#compact() || need() > this.#room) throw e;
    }
  }
  /** Makes both logs at least so long. */
  #resize(size) {
    for (const log of this.#logs) grow(log, log.getSize(), size);
    return size;
  }
  /** Writes the changes to the log. */
  #commit() {
    for (const n of this.#lazy) this.#ops.push(this.#describe(n));
    this.#lazy.clear();
    if (!this.#ops.length) return;
    const frame = this.#encode(this.#ops, this.#generation, this.#end);
    this.#ops = [];
    write(this.#logs[this.#which], frame, this.#end);
    this.#end += frame.length;
    this.#dirty = true;
  }
  /** Starts the other log with a snapshot. Returns whether there was space for it. */
  #compact() {
    this.#commit();
    const ops = [];
    for (const n of this.#nodes.values()) ops.push(this.#describe(n, true));
    for (const n of this.#nodes.values()) for (const [name, ino] of n.entries ?? []) ops.push(["name", n.ino, name, ino]);
    const generation = this.#generation + 1;
    const frame = this.#encode([MAGIC, generation, ops], generation, 0);
    const which = this.#generation ? 1 - this.#which : 0;
    const log = this.#logs[which];
    let room = Math.ceil((frame.length + 2 * this.#spare) / this.#step) * this.#step;
    try {
      grow(log, log.getSize(), room);
    } catch (e) {
      if (!isFull(e)) throw e;
      room = Math.min(...this.#logs.map((l) => l.getSize()));
      if (frame.length > room) return false;
    }
    this.#data.flush();
    write(log, frame, 0);
    log.flush();
    [this.#which, this.#generation, this.#end, this.#snapshot, this.#room] = [which, generation, frame.length, frame.length, room];
    for (const l of this.#logs) if (l.getSize() > room) l.truncate(room);
    this.#release();
    return true;
  }
  #release() {
    for (const { start, count } of this.#limbo.splice(0)) this.#blocks.give(start, count);
    this.#limboSize = 0;
    if (this.#data.getSize() > (this.#blocks.end + 1024) * BLOCK) this.#data.truncate(this.#blocks.end * BLOCK);
  }

  /** Writes everything through to the disk. */
  flush() {
    this.#commit();
    if (!this.#dirty) return;
    this.#data.flush();
    this.#logs[this.#which].flush();
    this.#dirty = false;
    this.#release();
  }
  close() {
    this.flush();
    for (const f of [this.#data, ...this.#logs]) f.close();
  }
  /** How many bytes the browser would still give. It is only for `df`. */
  set free(bytes) {
    this.#free = Math.max(bytes, 0);
    this.#little = this.#free < 1 << 26;
  }

  // What web/jarvis/p9.js asks of a file system.

  /** @param {any} o */
  #node({ mode, uid = 0, gid = 0, rdev = 0, target = 0 }, ino = this.#next++) {
    const t = now();
    const n = { ino, mode, uid, gid, nlink: isDir(mode) ? 2 : 1, size: target ? target.length : 0, atime: t, mtime: t, ctime: t, rdev, target, extents: [], refs: 0 };
    if (isDir(mode)) n.entries = new Map();
    this.#nodes.set(ino, n);
    return n;
  }
  #entries(dir) {
    if (!dir.entries) throw new Errno("NOTDIR");
    return dir.entries;
  }
  #child(dir, name) {
    const ino = this.#entries(dir).get(name);
    if (ino === undefined) throw new Errno("NOENT");
    return this.#nodes.get(ino);
  }
  /** Notes that a node has changed, for the next commit. */
  #changed(...nodes) {
    for (const n of new Set(nodes)) this.#ops.push(this.#describe(n)), this.#lazy.delete(n);
  }
  #name(dir, name, node) {
    dir.entries.set(name, node.ino);
    this.#ops.push(["name", dir.ino, name, node.ino]);
    dir.mtime = dir.ctime = now();
  }
  /** Takes a name away, and the node too if that was its last and nobody has it open. */
  #unname(dir, name, node) {
    dir.entries.delete(name);
    this.#ops.push(["unname", dir.ino, name]);
    dir.mtime = dir.ctime = node.ctime = now();
    if (node.entries) (node.nlink = 0), dir.nlink--;
    else node.nlink--;
    this.#changed(node);
    this.#forget(node);
  }
  #forget(node) {
    if (node.nlink || node.refs || !this.#nodes.delete(node.ino)) return;
    this.#cut(node, 0, false);
    this.#lazy.delete(node);
    this.#ops.push(["gone", node.ino]);
  }
  /** Gives up a file's blocks from `block` on. */
  #cut(node, block, log = true) {
    const cut = cutExtents(node.extents, block);
    if (cut.length && log) this.#ops.push(["cut", node.ino, block]);
    for (const x of cut) this.#limbo.push(x), (this.#limboSize += x.count);
  }

  stat(node) {
    return { ...node, blocks: node.extents.reduce((sum, x) => sum + x.count, 0) * (BLOCK / 512) };
  }
  lookup(dir, name) {
    return this.#child(dir, name);
  }
  list(dir) {
    return [...this.#entries(dir)].map(([name, ino]) => ({ name, ino, mode: this.#nodes.get(ino).mode }));
  }
  readlink(node) {
    if (!node.target) throw new Errno("INVAL");
    return node.target;
  }
  hold(node) {
    node.refs++;
  }
  drop(node) {
    if (--node.refs || node.nlink) return;
    this.#forget(node);
    this.#commit();
  }

  create(dir, name, attributes) {
    if (this.#entries(dir).has(name)) throw new Errno("EXIST");
    if (!dir.nlink) throw new Errno("NOENT");
    this.#reserve(2048 + 6 * (name.length + (attributes.target?.length ?? 0)));
    const node = this.#node(attributes);
    if (node.entries) dir.nlink++;
    this.#name(dir, name, node);
    this.#ops.unshift(this.#describe(node)); // before its name
    this.#changed(dir);
    this.#commit();
    return node;
  }
  link(node, dir, name) {
    if (node.entries) throw new Errno("PERM");
    if (this.#entries(dir).has(name)) throw new Errno("EXIST");
    if (!node.nlink || !dir.nlink) throw new Errno("NOENT");
    this.#reserve(2048 + 6 * name.length);
    node.nlink++;
    node.ctime = now();
    this.#name(dir, name, node);
    this.#changed(node, dir);
    this.#commit();
  }
  remove(dir, name, isDirectory) {
    const node = this.#child(dir, name);
    if (isDirectory && !node.entries) throw new Errno("NOTDIR");
    if (!isDirectory && node.entries) throw new Errno("ISDIR");
    if (node.entries?.size) throw new Errno("NOTEMPTY");
    this.#reserve(1024 + 6 * (name.length + (node.target?.length ?? 0)), 0);
    this.#unname(dir, name, node);
    this.#changed(dir);
    this.#commit();
    if (this.#limboSize > LIMBO) this.flush();
  }
  rename(from, name, to, newName) {
    const node = this.#child(from, name);
    const old = this.#entries(to).has(newName) ? this.#child(to, newName) : undefined;
    if (old === node) return;
    if (!to.nlink) throw new Errno("NOENT");
    if (old) {
      if (old.entries && !node.entries) throw new Errno("ISDIR");
      if (!old.entries && node.entries) throw new Errno("NOTDIR");
      if (old.entries?.size) throw new Errno("NOTEMPTY");
    }
    if (node.entries && this.#isBelow(to, node)) throw new Errno("INVAL");
    this.#reserve(4096 + 6 * (name.length + newName.length + (node.target?.length ?? 0) + (old?.target?.length ?? 0)));
    if (old) this.#unname(to, newName, old);
    from.entries.delete(name);
    this.#ops.push(["unname", from.ino, name]);
    from.mtime = from.ctime = node.ctime = now();
    this.#name(to, newName, node);
    if (node.entries && from !== to) from.nlink--, to.nlink++;
    this.#changed(node, from, to);
    this.#commit();
  }
  /** Whether `dir` is `top` or below it. */
  #isBelow(dir, top) {
    if (dir === top) return true;
    for (const ino of top.entries.values()) {
      const n = this.#nodes.get(ino);
      if (n.entries && this.#isBelow(dir, n)) return true;
    }
    return false;
  }

  read(node, buffer, at) {
    const end = Math.min(at + buffer.length, node.size);
    if (at >= end) return 0;
    buffer.fill(0, 0, end - at); // holes
    for (const x of node.extents) {
      const [from, to] = [Math.max(at, x.at * BLOCK), Math.min(end, (x.at + x.count) * BLOCK)];
      if (from < to) this.#data.read(buffer.subarray(from - at, to - at), { at: x.start * BLOCK + from - x.at * BLOCK });
    }
    return end - at;
  }

  write(node, data, at) {
    if (!data.length) return 0;
    try {
      return this.#write(node, data, at);
    } catch (e) {
      if (e.number !== E.NOSPC) throw e;
      // There may be some that was freed lately, or in small pieces.
      this.#little = true;
      this.flush();
      return this.#write(node, data, at);
    }
  }
  #write(node, data, at) {
    const end = at + data.length;
    if (end > MAX_SIZE) throw new Errno("FBIG");
    this.#reserve(4096 + 64 * Math.ceil(data.length / BLOCK));
    if (at > node.size) this.#zero(node, node.size, at);
    // Blocks first. If they do not all fit, none stay.
    const added = [];
    try {
      for (let b = Math.floor(at / BLOCK), last = Math.ceil(end / BLOCK); b < last; ) {
        const [has, count] = lookUp(node.extents, b, last - b);
        if (!has) {
          const before = b && lookUp(node.extents, b - 1, 1);
          const [start, n] = this.#blocks.find(count, before?.[0] ? before[0].start + b - before[0].at : this.#blocks.end, this.#little);
          const x = { at: b, start, count: n };
          added.push(x);
          // What of the new blocks this write leaves out has to read as zeroes.
          const [from, to] = [Math.max(at, b * BLOCK), Math.min(end, (b + n) * BLOCK)];
          let part = data.subarray(from - at, to - at);
          if (part.length < n * BLOCK) {
            part = new Uint8Array(n * BLOCK);
            part.set(data.subarray(from - at, to - at), from - b * BLOCK);
          }
          write(this.#data, part, start * BLOCK);
          b += n;
        } else {
          const [from, to] = [Math.max(at, b * BLOCK), Math.min(end, (b + count) * BLOCK)];
          write(this.#data, data.subarray(from - at, to - at), (has.start - has.at) * BLOCK + from);
          b += count;
        }
      }
    } catch (e) {
      for (const x of added) this.#blocks.give(x.start, x.count);
      throw e;
    }
    for (const x of added) {
      addExtent(node.extents, x);
      this.#ops.push(["grow", node.ino, x.at, x.start, x.count]);
    }
    node.mtime = node.ctime = now();
    this.#dirty = true;
    if (added.length || end > node.size) {
      node.size = Math.max(node.size, end);
      this.#changed(node);
      this.#commit();
    } else this.#lazy.add(node);
    return data.length;
  }
  /** What is after the end of a file in its last block is anything. Before the end moves on, it has to be zeroes. */
  #zero(node, size, to) {
    const [x] = lookUp(node.extents, Math.floor(size / BLOCK), 1);
    const n = Math.min(to, Math.ceil(size / BLOCK) * BLOCK) - size;
    if (x && n > 0) write(this.#data, new Uint8Array(n), (x.start - x.at) * BLOCK + size);
  }

  set(node, { mode, uid, gid, size, atime, mtime }) {
    this.#reserve(1024 + 6 * (node.target?.length ?? 0), size === undefined || size > node.size ? this.#spare : 0);
    const t = now();
    if (size !== undefined) {
      if (node.entries) throw new Errno("ISDIR");
      if (size > MAX_SIZE) throw new Errno("FBIG");
      if (size > node.size) this.#zero(node, node.size, size);
      else this.#cut(node, Math.ceil(size / BLOCK));
      node.size = size;
      node.mtime = t;
    }
    if (mode !== undefined) node.mode = (node.mode & S.FMT) | mode;
    if (uid !== undefined) node.uid = uid;
    if (gid !== undefined) node.gid = gid;
    if (atime) node.atime = atime;
    if (mtime) node.mtime = mtime;
    node.ctime = t;
    this.#changed(node);
    this.#commit();
    if (this.#limboSize > LIMBO) this.flush();
  }
  sync() {
    this.flush();
  }
  /** Everything, from the top down: `{ path, node }`, and `entry`, the first path of a file that has more. */
  *walk(node = this.root, path = "", seen = new Map()) {
    for (const [name, ino] of node.entries) {
      const n = this.#nodes.get(ino);
      const p = path + name;
      yield { path: p, node: n, entry: seen.get(n) };
      if (n.entries) yield* this.walk(n, `${p}/`, seen);
      else if (n.nlink > 1) seen.set(n, p);
    }
  }
  statfs() {
    const used = this.#blocks.end - this.#blocks.holes;
    const free = this.#blocks.holes + Math.floor(this.#free / BLOCK);
    return { blockSize: BLOCK, blocks: used + free, free, files: this.#nodes.size };
  }
}

/** Writes all of it, or says that there is no space. */
function write(file, data, at) {
  let n;
  try {
    n = file.write(data, { at });
  } catch (e) {
    throw isFull(e) ? new Errno("NOSPC") : e;
  }
  if (n !== data.length) throw new Errno("NOSPC");
}
/** Makes a file longer, with zeroes that take up space, so that it is there later. */
function grow(file, from, to) {
  const PIECE = 1 << 20;
  for (let at = from; at < to; at += PIECE) write(file, new Uint8Array(Math.min(PIECE, to - at)), at);
}

// Lists of { at, start, count }: blocks `at`... of a file are blocks `start`... of the
// data. They are in order, and those that could be one are.

/** The one with block `b`, and for how many blocks up to `max` that goes on. */
function lookUp(extents, b, max) {
  let [low, high] = [0, extents.length];
  while (low < high) {
    const mid = (low + high) >> 1;
    if (extents[mid].at + extents[mid].count <= b) low = mid + 1;
    else high = mid;
  }
  const x = extents[low];
  if (!x) return [undefined, max];
  return x.at <= b ? [x, Math.min(max, x.at + x.count - b)] : [undefined, Math.min(max, x.at - b)];
}
function addExtent(extents, { at, start, count }) {
  let i = extents.length;
  while (i && extents[i - 1].at > at) i--;
  const [before, after] = [extents[i - 1], extents[i]];
  const joins = (a, b) => a && b && a.at + a.count === b.at && a.start + a.count === b.start;
  const x = { at, start, count };
  if (joins(before, x)) {
    before.count += count;
    if (joins(before, after)) (before.count += after.count), extents.splice(i, 1);
  } else if (joins(x, after)) Object.assign(after, { at, start, count: count + after.count });
  else extents.splice(i, 0, x);
}
/** Cuts off block `b` and what comes after it. Returns what that frees. */
function cutExtents(extents, b) {
  const cut = [];
  while (extents.length) {
    const x = extents.at(-1);
    if (x.at >= b) cut.push(extents.pop());
    else {
      const keep = b - x.at;
      if (keep < x.count) cut.push({ start: x.start + keep, count: x.count - keep }), (x.count = keep);
      break;
    }
  }
  return cut;
}
