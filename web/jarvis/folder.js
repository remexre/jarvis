// Directories that the user has picked, as a file system for web/jarvis/p9.js: each is in
// the top directory by its name. docs/browser-files.md says what gets lost, since
// the browser's interface for them knows only names, sizes and times of change.
//
// The browser writes a file anew each time, to a copy that takes the file's place at
// the end, and that takes it up to half a second. So what changes is kept in memory
// and saved behind the program's back: soon after the file is closed, within seconds
// if it stays open, and before the answer to an fsync().
import { bytes, E, Errno, isDir, S, text } from "./p9.js";

/** How long to wait after a change, in ms: once the file is closed, and while it is open. */
const [CLOSED, OPEN] = [50, 1000];
/** How many files to save at once. */
const AT_ONCE = 16;
/** How many bytes may wait to be saved before programs have to wait instead. */
const WAITING = 1 << 28;
/** The largest file that can be changed, since it has to be in memory. */
const LARGEST = 2 ** 30;

/** Whose everything is: `user` in the guest, as in crates/9p. */
const USER = 1000;

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const toBrowser = (name) => {
  try {
    return decoder.decode(bytes(name));
  } catch {
    throw new Errno("INVAL");
  }
};
const fromBrowser = (name) => text(encoder.encode(name));

const ERRORS = {
  NotFoundError: "NOENT",
  NotAllowedError: "ACCES",
  SecurityError: "ACCES", // some names, such as .git in Chromium
  NoModificationAllowedError: "BUSY",
  InvalidModificationError: "NOTEMPTY",
  QuotaExceededError: "NOSPC",
};
/** Waits for the browser, and turns its errors into Linux's. */
async function ask(promise) {
  try {
    return await promise;
  } catch (e) {
    if (e instanceof Errno) throw e;
    if (e instanceof TypeError && /name/i.test(e.message)) throw new Errno("PERM"); // not a name that it allows
    throw ERRORS[e.name] ? new Errno(ERRORS[e.name]) : e;
  }
}

export class Folders {
  root = { ino: 1, top: true, kids: new Map(), refs: 0 };
  #inos = new Set([1]);
  #start = [Math.floor(Date.now() / 1000), 0];
  /** Files with changes that are not saved, by when they were first changed. */
  #unsaved = new Set();
  #waiting = 0; // bytes in them
  #saving = 0;
  #queue = [];
  #onUnsaved;
  /** When files that were saved had changed, by inode number. The browser says when it
   *  was done saving, and make wants them in the right order. */
  #times = new Map();

  /** @param {(count: number, error?: string) => void} onUnsaved is told how many files are not saved */
  constructor(onUnsaved = () => {}) {
    this.#onUnsaved = onUnsaved;
  }
  add(name, handle, readOnly) {
    this.root.kids.set(fromBrowser(name), this.#node(this.root, fromBrowser(name), handle, readOnly));
  }
  async forget(name) {
    const top = this.root.kids.get(fromBrowser(name));
    if (!top) return;
    await Promise.all([...this.#unsaved].filter((n) => n.of === top).map((n) => this.#save(n)));
    this.root.kids.delete(fromBrowser(name));
  }

  #node(dir, name, handle, readOnly = dir.readOnly) {
    // The same for the same path, so that listing a directory need not remember them.
    let ino = this.#ino(dir, name);
    while (this.#inos.has(ino)) ino++;
    this.#inos.add(ino);
    const node = { ino, dir, name, handle, readOnly, refs: 0, opens: 0 };
    node.of = dir.of ?? node;
    if (handle.kind === "directory") node.kids = new Map();
    return node;
  }
  #ino(dir, name) {
    // cyrb53, by bryc, public domain.
    let [a, b] = [0xdeadbeef ^ dir.ino, 0x41c6ce57 ^ (dir.ino / 2 ** 32)];
    for (let i = 0; i < name.length; i++) {
      a = Math.imul(a ^ name.charCodeAt(i), 2654435761);
      b = Math.imul(b ^ name.charCodeAt(i), 1597334677);
    }
    a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
    b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
    return 4294967296 * (2097151 & b) + (a >>> 0);
  }
  /** Takes a node out of the tree: whoever has it open keeps its contents. */
  async #detach(node) {
    if (node.opens && !node.kids && !node.data) await this.#load(node);
    node.gone = true;
    if (node.dir.kids.get(node.name) === node) node.dir.kids.delete(node.name);
    if (!node.opens) node.data = undefined;
    this.#settle(node);
  }
  #changes(dir) {
    if (dir.top) throw new Errno("PERM"); // only the user adds to that one
    if (dir.readOnly) throw new Errno("ROFS");
  }

  hold(node) {
    node.refs++;
  }
  drop(node) {
    if (--node.refs || node.top || (node.data && !node.gone)) return;
    // Nobody knows it any more. A picked folder itself stays.
    if (node.dir.top && !node.gone) return;
    this.#inos.delete(node.ino);
    if (node.dir.kids.get(node.name) === node && !node.kids?.size) node.dir.kids.delete(node.name);
  }
  open(node) {
    if (node.opens !== undefined) node.opens++;
  }
  release(node) {
    if (node.opens === undefined || --node.opens) return;
    if (node.gone) node.data = undefined;
    else if (node.data) this.#later(node, CLOSED);
  }

  async #file(node) {
    return (node.file = await ask(node.handle.getFile()));
  }
  async stat(node) {
    const s = { ino: node.ino, uid: USER, gid: USER, rdev: 0, atime: this.#start, mtime: this.#start, ctime: this.#start };
    if (node.top || node.kids) return { ...s, mode: S.DIR | 0o755, nlink: 2, size: 0 };
    let time = node.time;
    let size = node.data?.size;
    if (!node.data) {
      ({ size, lastModified: time } = await this.#file(node));
      const was = this.#times.get(node.ino);
      if (was?.saved === time) time = was.changed;
    }
    s.atime = s.mtime = s.ctime = [Math.floor(time / 1000), Math.floor((time % 1000) * 1e6)];
    return { ...s, mode: S.REG | 0o755, nlink: node.gone ? 0 : 1, size };
  }
  async lookup(dir, name) {
    if (!dir.kids) throw new Errno("NOTDIR");
    const known = dir.kids.get(name);
    if (dir.top) {
      if (!known) throw new Errno("NOENT");
      return known;
    }
    if (known?.data) return known; // no need to ask
    const handle = await this.#find(dir, name, known?.handle.kind);
    if (known?.handle.kind === handle.kind) return known;
    if (known) await this.#detach(known); // it has become something else
    const node = this.#node(dir, name, handle);
    dir.kids.set(name, node);
    return node;
  }
  /** What there is by that name. It might be a file or a directory, and only a guess can tell. */
  async #find(dir, name, guess = "file") {
    const n = toBrowser(name);
    const get = { file: () => dir.handle.getFileHandle(n), directory: () => dir.handle.getDirectoryHandle(n) };
    try {
      return await get[guess]();
    } catch (e) {
      if (e.name === "TypeMismatchError") return ask(get[guess === "file" ? "directory" : "file"]());
      if (e instanceof TypeError) throw new Errno("NOENT"); // no such name can be
      return ask(Promise.reject(e));
    }
  }
  async list(dir) {
    if (!dir.kids) throw new Errno("NOTDIR");
    const list = [];
    const add = (name, kind) => list.push({ name, ino: dir.kids.get(name)?.ino ?? this.#ino(dir, name), mode: kind === "directory" ? S.DIR : S.REG });
    if (dir.top) for (const name of dir.kids.keys()) add(name, "directory");
    else {
      const all = async () => {
        for await (const [name, { kind }] of dir.handle.entries()) {
          const n = fromBrowser(name);
          if (n.endsWith(".crswap") && dir.kids.get(n.slice(0, -7))?.saving) continue; // Chromium's copy
          add(n, kind);
        }
      };
      await ask(all());
    }
    return list;
  }
  readlink() {
    throw new Errno("INVAL");
  }

  async create(dir, name, { mode }) {
    this.#changes(dir);
    if (!isDir(mode) && (mode & S.FMT) !== S.REG) throw new Errno("PERM"); // links, pipes and so on
    try {
      await this.#find(dir, name);
    } catch (e) {
      if (e.number !== E.NOENT) throw e;
      const n = toBrowser(name);
      const handle = await ask(isDir(mode) ? dir.handle.getDirectoryHandle(n, { create: true }) : dir.handle.getFileHandle(n, { create: true }));
      const known = dir.kids.get(name);
      if (known) await this.#detach(known); // somebody else has removed it
      const node = this.#node(dir, name, handle);
      dir.kids.set(name, node);
      return node;
    }
    throw new Errno("EXIST");
  }
  link() {
    throw new Errno("PERM");
  }
  async remove(dir, name, isDirectory) {
    this.#changes(dir);
    const node = await this.lookup(dir, name);
    if (isDirectory && !node.kids) throw new Errno("NOTDIR");
    if (!isDirectory && node.kids) throw new Errno("ISDIR");
    if (node.opens && !node.kids && !node.data) await this.#load(node); // while it is there
    node.gone = true; // so that nothing is saved from here on
    try {
      await node.saving;
      await ask(dir.handle.removeEntry(toBrowser(name)));
    } catch (e) {
      node.gone = false;
      throw e;
    }
    await this.#detach(node);
  }
  async rename(from, name, to, newName) {
    this.#changes(from);
    this.#changes(to);
    const node = await this.lookup(from, name);
    // Directories cannot be moved. Programs like mv take this for a reason to copy.
    if (node.kids || from.of !== to.of) throw new Errno("XDEV");
    const old = await this.lookup(to, newName).catch((e) => {
      if (e.number !== E.NOENT) throw e;
    });
    if (old === node) return;
    if (old?.kids) throw new Errno("ISDIR");
    if (old?.opens && !old.data) await this.#load(old);
    // What takes another file's place has to be whole by then.
    if (node.data) await this.#save(node);
    if (old) old.gone = true;
    try {
      await old?.saving;
      const n = toBrowser(newName);
      if (node.handle.move) await ask(node.handle.move(to.handle, n));
      else {
        const handle = await ask(to.handle.getFileHandle(n, { create: true }));
        const w = await ask(handle.createWritable());
        await ask(w.write(await this.#file(node)));
        await ask(w.close());
        await ask(from.handle.removeEntry(toBrowser(name)));
        node.handle = handle;
      }
    } catch (e) {
      if (old) old.gone = false;
      throw e;
    }
    if (old) await this.#detach(old);
    from.kids.delete(name);
    to.kids.set(newName, Object.assign(node, { dir: to, name: newName }));
  }

  async read(node, buffer, at) {
    if (node.data) {
      const { bytes, size } = node.data;
      const part = bytes.subarray(at, Math.min(at + buffer.length, size));
      buffer.set(part);
      return part.length;
    }
    for (let again = false; ; again = true) {
      const file = (!again && node.file) || (await this.#file(node));
      try {
        const part = new Uint8Array(await file.slice(at, at + buffer.length).arrayBuffer());
        buffer.set(part);
        return part.length;
      } catch (e) {
        if (again) await ask(Promise.reject(e)); // else it has changed since we looked
      }
    }
  }
  /** Gets a file into memory, or the first `size` bytes of it. */
  async #load(node, size = Infinity) {
    const file = size ? await this.#file(node) : new Blob();
    if (file.size > LARGEST) throw new Errno("FBIG");
    const bytes = new Uint8Array(await ask(file.slice(0, size).arrayBuffer()));
    node.time = file.lastModified ?? Date.now();
    node.data = { bytes, size: bytes.length, version: 0, saved: 0 };
  }
  #resize(node, size) {
    if (size > LARGEST) throw new Errno("FBIG");
    const { data } = node;
    if (size > data.bytes.length) {
      const more = new Uint8Array(Math.min(LARGEST, Math.max(size, 2 * data.bytes.length, 4096)));
      more.set(data.bytes.subarray(0, data.size));
      data.bytes = more;
    } else if (size > data.size) data.bytes.fill(0, data.size, size);
    data.size = size;
  }
  async write(node, data, at) {
    if (node.readOnly) throw new Errno("ROFS");
    if (!data.length) return 0;
    if (!node.data) await this.#load(node);
    if (at + data.length > node.data.size) this.#resize(node, at + data.length);
    node.data.bytes.set(data, at);
    await this.#changed(node);
    return data.length;
  }
  async set(node, { uid, gid, size }) {
    if (node.top || node.readOnly) throw new Errno("ROFS");
    // As with directories of the host. Root may think that what it makes is its own.
    if ([uid, gid].some((id) => id && id !== USER)) throw new Errno("PERM");
    if (size === undefined) return; // modes and times go nowhere
    if (node.kids) throw new Errno("ISDIR");
    if (!node.data) await this.#load(node, size);
    this.#resize(node, size);
    await this.#changed(node);
  }

  async #changed(node) {
    node.data.version++;
    node.time = Date.now();
    if (node.gone) return;
    if (!this.#unsaved.has(node)) {
      this.#unsaved.add(node);
      this.#onUnsaved(this.#unsaved.size);
    }
    this.#waiting += node.data.size - (node.counted ?? 0);
    node.counted = node.data.size;
    if (!node.timer) this.#later(node, node.opens ? Math.max(OPEN, 4 * (node.took ?? 0)) : CLOSED);
    while (this.#waiting > WAITING && this.#unsaved.size) await this.#save(this.#unsaved.values().next().value).catch(() => (this.#waiting = 0));
  }
  #later(node, ms) {
    clearTimeout(node.timer);
    node.timer = setTimeout(() => this.#save(node).catch(() => !node.gone && this.#later(node, 5000)), ms);
  }
  #settle(node) {
    clearTimeout(node.timer);
    node.timer = undefined;
    if (!this.#unsaved.delete(node)) return;
    this.#waiting -= node.counted;
    node.counted = 0;
    this.#onUnsaved(this.#unsaved.size);
  }
  /** Saves a file. Resolves when what it holds now is in the folder. */
  async #save(node) {
    clearTimeout(node.timer);
    node.timer = undefined;
    const version = node.data?.version;
    while (node.data && node.data.saved < version && !node.gone) {
      node.saving ??= this.#write(node).finally(() => (node.saving = undefined));
      await node.saving;
    }
  }
  async #write(node) {
    if (this.#saving >= AT_ONCE) await new Promise((go) => this.#queue.push(go));
    this.#saving++;
    const start = performance.now();
    try {
      if (node.gone) return;
      const { data } = node;
      const { version } = data;
      const w = await ask(node.handle.createWritable());
      await ask(w.write(data.bytes.slice(0, data.size)));
      await ask(w.close());
      this.#times.set(node.ino, { saved: (await this.#file(node)).lastModified, changed: node.time });
      data.saved = version;
      node.took = performance.now() - start;
      if (data.version !== version || node.gone) return; // there is more by now
      node.data = node.file = undefined;
      this.#settle(node);
      if (!node.refs) node.refs++, this.drop(node);
    } catch (e) {
      this.#onUnsaved(this.#unsaved.size, `${toBrowser(node.name)}: ${e.message}`);
      throw e;
    } finally {
      this.#saving--;
      this.#queue.shift()?.();
    }
  }
  async sync(node) {
    if (node.kids) for (const n of [...this.#unsaved]) (node.top || n.of === node.of) && (await this.#save(n));
    else await this.#save(node);
  }
  statfs() {
    return { blockSize: 4096, blocks: 2 ** 28, free: 2 ** 28, files: 0 }; // nobody says
  }
}
