// File systems that a page can give a machine without any server:
//   new Machine({ mounts: [await browserFiles(), folders] })
// docs/browser-files.md.

/** A worker that answers calls. */
class Files {
  #worker = new Worker(new URL("./files-worker.js", import.meta.url), { type: "module" });
  #calls = new Map();
  #next = 0;
  #failed;
  tag;

  /** @param {string} [tag] @param {(news: any) => void} [onNews] */
  constructor(tag, onNews = () => {}) {
    this.tag = tag;
    this.#worker.onmessage = ({ data }) => {
      const c = this.#calls.get(data.id);
      if (!c) return onNews(data);
      this.#calls.delete(data.id);
      if (data.error === undefined) c.done(data.result);
      else c.fail(Object.assign(new Error(data.error), { name: data.name ?? "Error" }));
    };
    this.#worker.onerror = (e) => {
      this.#failed = new Error(e.message ?? "their worker did not load");
      for (const c of this.#calls.values()) c.fail(this.#failed);
      this.#calls.clear();
    };
  }
  call(call, argument, transfer = []) {
    return new Promise((done, fail) => {
      if (this.#failed) return fail(this.#failed);
      this.#calls.set(++this.#next, { done, fail });
      this.#worker.postMessage({ id: this.#next, call, argument }, transfer);
    });
  }
  /** What a machine calls with each message of the guest: see web/jarvis/mount.js. */
  request(message) {
    return this.call("message", message);
  }
  end() {
    this.#worker.terminate();
    this.#failed = new Error("the files are closed");
    for (const c of this.#calls.values()) c.fail(this.#failed);
    this.#calls.clear();
  }
}

/** Files in the browser's private storage for this site. */
class BrowserFiles extends Files {
  /** How much there is: { bytes, files }. */
  usage = () => this.call("usage");
  /** All of it as a tar archive, in a Blob. */
  archive = () => this.call("archive");
  /** Lets go of them, so that another page can have them. The guest gets I/O errors from here on. */
  async close() {
    await this.call("close");
    this.end();
  }
  /** Removes all of them for good, and lets go as `close` does. */
  async remove() {
    await this.call("remove");
    this.end();
  }
}

/**
 * Opens the files that this site keeps in the browser, or makes a place for them.
 * Only one page can have them at a time. Fails if another has them, if the browser
 * does not let the site keep any, or if they are damaged.
 * @param {object} [o]
 * @param {string} [o.path] where the guest has them
 * @param {string} [o.name] a site can have several
 * @param {number} [o.wait] ms to wait for a page that is just closing
 */
export async function browserFiles({ path = "/home", name = "home", wait = 2000 } = {}) {
  if (!navigator.storage?.getDirectory || !navigator.locks) throw new Error("this browser does not let pages keep files");
  const files = new BrowserFiles(`${path}:own`); // nobody else can change them
  try {
    await files.call("browser", { name, wait });
  } catch (e) {
    files.end();
    if (e.name === "SecurityError") throw new Error("this browser does not let pages keep files here. Some do not in private windows");
    throw e;
  }
  return files;
}
/** Removes files that cannot be opened, for good. */
export async function discardBrowserFiles(name = "home") {
  const files = new Files();
  await files.call("discard", { name }).finally(() => files.end());
}

/** Whether this browser lets the user pick directories: those made from Chromium do. */
export const canPickFolders = () => typeof globalThis.showDirectoryPicker === "function";

/**
 * Directories of this computer that the user picks. Each is in `path` by its name, and
 * comes and goes while the machine runs. The browser remembers which, and may want the
 * user to allow them again.
 */
export class PickedFolders extends Files {
  #name;
  /** By name: { name, handle, readOnly, connected } */
  #folders = new Map();
  /** How many files have changes that are not in the folder yet. */
  unsaved = 0;
  /** Called when `unsaved` or the list changes, with a message if something went wrong. */
  onChange = /** @type {(error?: string) => void} */ (() => {});

  constructor({ path = "/media", name = "folders" } = {}) {
    super(path, ({ unsaved, error }) => {
      this.unsaved = unsaved;
      this.onChange(error);
    });
    this.#name = name;
    addEventListener("beforeunload", (e) => this.unsaved && e.preventDefault());
  }
  /** Starts, and connects the folders of last time that the browser still allows. */
  static async open(o) {
    const f = new PickedFolders(o);
    await f.call("folders");
    for (const folder of await f.#remembered("readonly", (s) => s.getAll())) {
      f.#folders.set(folder.name, { ...folder, connected: false });
      if ((await folder.handle.queryPermission({ mode: mode(folder) })) === "granted") await f.#connect(folder.name);
    }
    return f;
  }
  /** [{ name, readOnly, connected }] */
  list() {
    return [...this.#folders.values()].map(({ name, readOnly, connected }) => ({ name, readOnly, connected }));
  }
  /** Lets the user pick one. Only in answer to a click. Returns its name, or nothing if they did not. */
  async pick({ readOnly = false } = {}) {
    let handle;
    try {
      handle = await /** @type {any} */ (globalThis).showDirectoryPicker({ mode: mode({ readOnly }), id: "jarvis" });
    } catch (e) {
      if (e.name === "AbortError") return;
      throw e;
    }
    let name = handle.name.replace(/[/\0]/g, "_") || "folder"; // the top of a disk may have none
    for (const f of this.#folders.values()) if (f.readOnly === readOnly && (await f.handle.isSameEntry(handle))) name = f.name;
    const base = name;
    for (let i = 2; this.#folders.has(name) && !(await this.#folders.get(name).handle.isSameEntry(handle) && this.#folders.get(name).readOnly === readOnly); i++) name = `${base}-${i}`;
    this.#folders.set(name, { name, handle, readOnly, connected: false });
    await this.#remembered("readwrite", (s) => s.put({ name, handle, readOnly }));
    await this.connect(name);
    return name;
  }
  /** Connects one of last time. Only in answer to a click. Returns whether the user allows it. */
  async connect(name) {
    const f = this.#folders.get(name);
    if ((await f.handle.requestPermission({ mode: mode(f) })) !== "granted") return false;
    await this.#connect(name);
    return true;
  }
  async #connect(name) {
    const f = this.#folders.get(name);
    if (!f.connected) await this.call("add", { name, handle: f.handle, readOnly: f.readOnly });
    f.connected = true;
    this.onChange();
  }
  /** Takes one away, once everything in it is saved. The folder stays as it is. */
  async forget(name) {
    if (this.#folders.get(name)?.connected) await this.call("forget", { name });
    this.#folders.delete(name);
    await this.#remembered("readwrite", (s) => s.delete(name));
    this.onChange();
  }
  /** Resolves when everything is saved. */
  save = () => this.call("save");

  /** Does something with the list that lasts. */
  async #remembered(how, f) {
    const result = (r) => new Promise((done, fail) => ((r.onsuccess = () => done(r.result)), (r.onerror = () => fail(r.error))));
    const open = indexedDB.open(`jarvis ${this.#name}`, 1);
    open.onupgradeneeded = () => open.result.createObjectStore("folders", { keyPath: "name" });
    const db = await result(open);
    try {
      return await result(f(db.transaction("folders", how).objectStore("folders")));
    } finally {
      db.close();
    }
  }
}
const mode = ({ readOnly }) => (readOnly ? "read" : "readwrite");
