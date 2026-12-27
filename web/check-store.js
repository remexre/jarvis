// Tests web/jarvis/store.js with random changes next to a file system that is too simple to
// be wrong, and with ends that come at any moment:
//   node web/check-store.js [RUNS] [FIRST SEED]
//   - the page goes away: between any two writes to the browser's files, or in one
//   - the power goes: what was not flushed is there in part, in any order
//   - there is no more space
import { isDir, S } from "./jarvis/p9.js";
import { Store } from "./jarvis/store.js";
import { tar } from "./jarvis/tar.js";
import { crc32 } from "node:zlib";

const [runs, first] = [Number(process.argv[2] ?? 60), Number(process.argv[3] ?? 1)];

let state;
const random = (n) => {
  state ^= state << 13;
  state ^= state >>> 17;
  state ^= state << 5;
  return (state >>> 0) % n;
};
const pick = (list) => list[random(list.length)];

/** Shared by a store's files: how much space there is, and when to go away. */
class Disk {
  limit = Infinity;
  /** The writes that no flush has covered. */
  loose = [];
  logStep = 1 << 12; // so that it often starts a new log
  files = [0, 1, 2].map(() => new MemoryFile(this));
  /** Called before each write, with a function that does only a part of it. */
  onWrite = () => {};
  get store() {
    return new Store({ data: this.files[0], logs: [this.files[1], this.files[2]] }, { logStep: this.logStep });
  }
  copy() {
    const d = new Disk();
    d.logStep = this.logStep;
    d.files.forEach((f, i) => f.set(this.files[i].bytes));
    return d;
  }
}
class MemoryFile {
  constructor(disk) {
    this.disk = disk;
    this.set(new Uint8Array());
  }
  set(bytes) {
    this.bytes = bytes.slice();
    this.flushed = bytes.slice();
  }
  getSize = () => this.bytes.length;
  read(buffer, { at }) {
    const part = this.bytes.subarray(at, at + buffer.length);
    buffer.set(part);
    return part.length;
  }
  put(data, at) {
    if (at + data.length > this.bytes.length) {
      const more = new Uint8Array(at + data.length);
      more.set(this.bytes);
      this.bytes = more;
    }
    this.bytes.set(data, at);
  }
  write(data, { at }) {
    const grows = at + data.length - this.bytes.length;
    if (grows > 0 && this.disk.files.reduce((n, f) => n + f.bytes.length, grows) > this.disk.limit) {
      if (random(2)) this.put(data.subarray(0, random(data.length)), at); // as much as fits, for all that anybody says
      throw new DOMException("full", "QuotaExceededError");
    }
    this.disk.onWrite((n) => this.put(data.subarray(0, n), at), data.length);
    this.put(data, at);
    this.disk.loose.push([this, data.slice(), at]);
    return data.length;
  }
  truncate(size) {
    const b = new Uint8Array(size);
    b.set(this.bytes.subarray(0, size));
    this.bytes = b;
    this.disk.loose.push([this, size]);
  }
  flush() {
    this.flushed = this.bytes.slice();
    this.disk.loose = this.disk.loose.filter(([f]) => f !== this);
  }
  close() {}
}

/** The file system to compare with. Nodes are plain objects that hold their own contents. */
class Plain {
  root = plainNode({ mode: S.DIR | 0o755 });
  create(dir, name, a) {
    dir.entries.set(name, plainNode(a));
    return dir.entries.get(name);
  }
  link(node, dir, name) {
    dir.entries.set(name, node);
  }
  remove(dir, name) {
    dir.entries.delete(name);
  }
  rename(from, name, to, newName) {
    const n = from.entries.get(name);
    if (to.entries.get(newName) === n) return;
    from.entries.delete(name);
    to.entries.set(newName, n);
  }
  write(n, data, at) {
    if (!data.length) return;
    if (at + data.length > n.contents.length) this.set(n, { size: at + data.length });
    n.contents.set(data, at);
  }
  set(n, { size, mode }) {
    if (mode !== undefined) n.mode = (n.mode & S.FMT) | mode;
    if (size === undefined) return;
    const b = new Uint8Array(size);
    b.set(n.contents.subarray(0, size));
    n.contents = b;
  }
}
const plainNode = ({ mode, target }) => ({ mode, target, contents: new Uint8Array(), entries: isDir(mode) ? new Map() : undefined });

const hash = (b) => crc32(b, b.length);
/** A tree in lines, with a number for each file so that links to one show. */
function dump(root, children, contents) {
  const lines = [];
  const seen = new Map();
  (function visit(dir, path) {
    for (const [name, n] of [...children(dir)].sort(([a], [b]) => (a < b ? -1 : 1))) {
      if (!seen.has(n)) seen.set(n, seen.size);
      lines.push(`${path}${name} #${seen.get(n)} ${n.mode.toString(8)} ${n.target || ""} ${n.entries || n.target ? "" : hash(contents(n))}`);
      if (n.entries) visit(n, `${path}${name}/`);
    }
  })(root, "/");
  return lines.join("\n");
}
const dumpPlain = (p) => dump(p.root, (d) => d.entries, (n) => n.contents);
const dumpStore = (s) =>
  dump(s.root, (d) => [...d.entries.keys()].map((k) => [k, s.lookup(d, k)]), (n) => {
    const b = new Uint8Array(n.size + 1).fill(7);
    if (s.read(n, b, 0) !== n.size || b[n.size] !== 7) throw new Error("a read of the wrong length");
    return b.subarray(0, n.size);
  });
const hashes = (s) => {
  const of = new Map();
  for (const { node } of s.walk()) {
    const b = new Uint8Array(node.entries || node.target ? 0 : node.size);
    s.read(node, b, 0);
    of.set(node.ino, hash(b));
  }
  return of;
};
const nlinks = (s) => {
  const want = new Map([[s.root, 2]]);
  for (const { node, path } of s.walk()) {
    want.set(node, (want.get(node) ?? (node.entries ? 1 : 0)) + 1);
    if (node.entries) {
      const parent = path.includes("/") ? path.slice(0, path.lastIndexOf("/")).split("/").reduce((d, k) => s.lookup(d, k), s.root) : s.root;
      want.set(parent, want.get(parent) + 1);
    }
  }
  for (const [n, count] of want) if (n.nlink !== count) throw new Error(`node ${n.ino} has ${n.nlink} links, not ${count}`);
};

/** One random change, as a function to do to either. Paths, since nodes differ. */
function change(plain) {
  const dirs = [[]];
  const files = [];
  const all = [];
  (function visit(d, path) {
    for (const [k, n] of d.entries) {
      const p = [...path, k];
      all.push(p);
      if (n.entries) dirs.push(p), visit(n, p);
      else if (!n.target) files.push(p);
    }
  })(plain.root, []);
  const at = (fs, p) => p.reduce((d, k) => (fs === plain ? d.entries.get(k) : fs.lookup(d, k)), fs.root);
  const dir = pick(dirs);
  const name = pick(["a", "b", "c", "d", "e", "f", "\xc3\xa4", "long".repeat(20)]);
  const exists = at(plain, dir).entries.has(name);
  const old = pick(all);
  const file = pick(files);
  const size = () => pick([1, 3, 4096, 4097, 100, 9000, 70000, 131072]);
  switch (pick(["create", "create", "mkdir", "symlink", "link", "remove", "remove", "rename", "rename", "write", "write", "write", "write", "write", "truncate", "chmod"])) {
    case "create": return !exists && ((fs) => fs.create(at(fs, dir), name, { mode: S.REG | 0o644 }));
    case "mkdir": return !exists && dirs.length < 8 && ((fs) => fs.create(at(fs, dir), name, { mode: S.DIR | 0o755 }));
    case "symlink": return !exists && ((fs) => fs.create(at(fs, dir), name, { mode: S.LNK | 0o777, target: "somewhere/\xff" }));
    case "link": return file && !exists && ((fs) => fs.link(at(fs, file), at(fs, dir), name));
    case "remove": {
      const n = old && at(plain, old);
      return n && !n.entries?.size && ((fs) => fs.remove(at(fs, old.slice(0, -1)), old.at(-1), Boolean(n.entries)));
    }
    case "rename": {
      if (!old || old.every((k, i) => dir[i] === k)) return;
      const [n, over] = [at(plain, old), exists && at(plain, [...dir, name])];
      if (over && (Boolean(over.entries) !== Boolean(n.entries) || over.entries?.size)) return;
      return (fs) => fs.rename(at(fs, old.slice(0, -1)), old.at(-1), at(fs, dir), name);
    }
    case "write": {
      if (!file) return;
      const data = new Uint8Array(size()).map(() => random(256));
      const start = pick([0, 0, at(plain, file).contents.length, random(200000), 4096 * random(20)]);
      return Object.assign((fs) => fs.write(change.file = at(fs, file), data, start), { file: true });
    }
    case "truncate": {
      const to = pick([0, 0, 1, 4096, random(200000)]);
      return file && ((fs) => fs.set(change.file = at(fs, file), { size: to }));
    }
    case "chmod": {
      const mode = random(0o7777);
      return file && ((fs) => fs.set(at(fs, file), { mode }));
    }
  }
}

const same = (got, want, what) => {
  if (got !== want) throw new Error(`${what}\n--- got\n${got}\n--- want\n${want}`);
};
class Gone extends Error {}

function run(seed) {
  state = (seed * 2654435761) | 1;
  const calm = seed % 2 ? 1 : 10; // so that logs get long
  let disk = new Disk();
  let store = disk.store;
  let plain = new Plain();
  const count = { ends: 0, cuts: 0, full: 0 };
  let dumps = [""]; // since the last flush
  let flushed = new Map(); // what was in files then
  const written = new Set(); // and which have been written to since
  const settled = () => ((dumps = [dumpPlain(plain)]), (flushed = hashes(store)), written.clear());
  for (let i = 0; i < 400; i++) {
    const f = change(plain);
    if (!f) continue;
    const before = dumps.at(-1);
    // Sometimes the page goes away in the middle.
    const goes = random(12 * calm) === 0;
    let writes = random(4);
    disk.onWrite = (part, length) => {
      if (!goes || writes-- > 0) return;
      if (writes === -1) part(random(length + 1));
      throw new Gone();
    };
    disk.limit = random(10) ? Infinity : disk.files.reduce((n, x) => n + x.bytes.length, random(3) * 65536);
    let ended;
    change.file = undefined;
    try {
      f(store);
    } catch (e) {
      ended = e;
      if (!(e instanceof Gone) && e.number !== 28) throw e;
    }
    disk.onWrite = () => {};
    disk.limit = Infinity;
    if (change.file) written.add(change.file.ino);
    if (!ended) f(plain);
    const after = ended ? (() => { const p = structuredClone(plain.root); f(plain); const d = dumpPlain(plain); plain.root = p; return d; })() : dumpPlain(plain);
    if (ended && !(ended instanceof Gone)) {
      // Full: nothing happened, but that a write may have written over some of the file.
      count.full++;
      same(dumpStore(disk.copy().store), dumpStore(store), "stored after a change that did not fit");
      if (!f.file) same(dumpStore(store), before, "after a change that did not fit");
      else {
        const strip = (s) => s.replace(/ -?\d+$/gm, " ");
        same(strip(dumpStore(store)), strip(before), "after a write that did not fit");
        plain = copyOf(store);
        dumps.push(dumpPlain(plain));
      }
    } else if (ended) {
      count.ends++;
      disk = disk.copy();
      store = disk.store;
      const got = dumpStore(store);
      // All of the change or none, but that some of a write may be there.
      if (got !== after && !f.file) same(got, before, "after going away");
      const strip = (s) => s.replace(/ -?\d+$/gm, " ");
      if (f.file && strip(got) !== strip(after)) same(strip(got), strip(before), "after going away in a write");
      plain = copyOf(store);
      settled();
    } else {
      dumps.push(after);
      if (random(10) === 0) same(dumpStore(store), after, "as it goes");
    }
    if (random(15) === 0) store.flush(), settled();
    if (random(40) === 0) {
      // The power goes. What was flushed holds, and names and sizes are as they were
      // at some time since.
      count.cuts++;
      const d = new Disk();
      d.files.forEach((x, k) => x.set(disk.files[k].flushed));
      for (const [file, data, at] of disk.loose) {
        const to = d.files[disk.files.indexOf(file)];
        if (random(2)) typeof data === "number" ? random(2) && to.truncate(data) : to.put(data.subarray(0, random(2) ? data.length : random(data.length)), at);
      }
      const strip = (s) => s.replace(/ -?\d+$/gm, " ");
      const got = dumpStore(d.store);
      if (!dumps.some((x) => strip(x) === strip(got))) same(got, dumps[0], "after a power cut");
      // And nothing has happened to files that nobody wrote to, even if one was removed
      // since and is back now.
      for (const [ino, h] of hashes(d.store))
        if (flushed.has(ino) && !written.has(ino) && flushed.get(ino) !== h) same(dumpStore(d.store), dumps[0], `after a power cut, file ${ino}`);
    }
    if (random(30 * calm) === 0) {
      store.close();
      disk = disk.copy();
      store = disk.store;
      same(dumpStore(store), dumps.at(-1), "after a restart");
      settled();
    }
    nlinks(store);
  }
  // Files that are open and have no name live until they are closed, and no longer.
  const n = store.create(store.root, "open", { mode: S.REG | 0o600 });
  store.hold(n);
  store.write(n, new Uint8Array(5000).fill(1), 0);
  store.remove(store.root, "open", false);
  const b = new Uint8Array(6000);
  if (store.read(n, b, 0) !== 5000 || b[4999] !== 1) throw new Error("an open file without a name is gone");
  disk = disk.copy();
  same(dumpStore(disk.store), dumpPlain(plain), "a file that was open and had no name is still there");
  store.drop(n);
  store.flush();
  const { files, blocks, free } = store.statfs();
  let [reachable, used] = [1, 0];
  for (const { entry, node } of store.walk()) if (entry === undefined) reachable++, (used += store.stat(node).blocks / 8);
  if (files !== reachable) throw new Error(`${files} files, and ${reachable} with a name`);
  if (blocks - free !== used) throw new Error(`${blocks - free} blocks in use, and ${used} in files`);
  for (const _ of tar(store));
  return count;
}
function copyOf(store) {
  const plain = new Plain();
  const made = new Map([[store.root, plain.root]]);
  for (const { path, node } of store.walk()) {
    const parts = path.split("/");
    const dir = parts.slice(0, -1).reduce((d, k) => d.entries.get(k), plain.root);
    if (!made.has(node)) {
      const c = plainNode(node);
      c.target = node.target || undefined;
      if (!node.entries) store.read(node, (c.contents = new Uint8Array(node.size)), 0);
      made.set(node, c);
    }
    dir.entries.set(parts.at(-1), made.get(node));
  }
  return plain;
}

/** With no space at all, files can still be removed, and that makes some. */
function full(logStep, known) {
  state = 1;
  const disk = new Disk();
  disk.logStep = logStep;
  const store = disk.store;
  const file = (k) => store.create(store.root, `file ${k}`, { mode: S.REG | 0o644 });
  const until = (f) => {
    for (let k = 0; k < 1e5; k++)
      try {
        f(k);
      } catch (e) {
        if (e.number !== 28) throw e;
        return k;
      }
    throw new Error("it does not get full");
  };
  let n = 0;
  for (; n < 300; n++) store.write(file(n), new Uint8Array(5000).fill(n), 0);
  disk.limit = disk.files.reduce((n, x) => n + x.bytes.length, 0);
  if (known) store.free = 0;
  n += until((k) => file(n + k));
  for (let k = 0; k < 3000; k++)
    try {
      store.set(store.lookup(store.root, `file ${k % n}`), { mode: k & 0o777 });
    } catch (e) {
      if (e.number !== 28) throw e; // but mostly the log starts anew
    }
  same(dumpStore(disk.copy().store), dumpStore(store), "stored when full");
  until(() => store.write(store.lookup(store.root, "file 0"), new Uint8Array(4096), store.lookup(store.root, "file 0").size));
  // Every other one, so that what gets free is in pieces.
  for (let k = 1; k < n; k += 2) store.remove(store.root, `file ${k}`, false);
  store.write(file("in pieces"), new Uint8Array(100000).fill(2), 0);
  same(dumpStore(disk.copy().store), dumpStore(store), "stored in pieces");
  for (let k = 2; k < n; k += 2) store.remove(store.root, `file ${k}`, false);
  same(dumpStore(disk.copy().store), dumpStore(store), "stored after removing");
  store.write(file("new"), new Uint8Array(500000).fill(1), 0);
  same(dumpStore(disk.copy().store), dumpStore(store), "stored after using that space");
}
for (const step of [1 << 12, 1 << 16, 1 << 20]) for (const known of [true, false]) full(step, known);
console.log("ok   a full disk");

const total = { ends: 0, cuts: 0, full: 0 };
for (let seed = first; seed < first + runs; seed++) {
  try {
    const c = run(seed);
    for (const k in total) total[k] += c[k];
  } catch (e) {
    console.log(`FAIL seed ${seed}: ${e.stack}`);
    process.exit(1);
  }
}
console.log(`ok   ${runs} runs of random changes, ${total.ends} times the page went away in one, ${total.cuts} power cuts, ${total.full} times no space`);
