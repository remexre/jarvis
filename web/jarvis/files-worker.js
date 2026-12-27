// The worker behind web/jarvis/files.js: answers the guest's messages for a file system,
// and does what the page asks of it.
import { Folders } from "./folder.js";
import { Server } from "./p9.js";
import { Store } from "./store.js";
import { tar } from "./tar.js";

const FLUSH = 5000; // ms
const FILES = ["data", "log.0", "log.1"];

let fs;
let server;
const calls = {
  /** The browser's private storage. Fails if another page has it. */
  async browser({ name, wait }) {
    const signal = AbortSignal.timeout(wait);
    // Held until this worker ends.
    await new Promise((done, fail) =>
      navigator.locks.request(`jarvis files ${name}`, { signal }, () => (done(), new Promise(() => {}))).catch((e) =>
        fail(e.name === "TimeoutError" || e.name === "AbortError" ? new Error("another tab has them open") : e)));
    const dir = await (await jarvisDirectory(true)).getDirectoryHandle(name, { create: true });
    const handles = [];
    for (const f of FILES) {
      const file = await dir.getFileHandle(f, { create: true });
      for (;;)
        try {
          handles.push(await file.createSyncAccessHandle());
          break;
        } catch (e) {
          // A page that has just gone may still hold them.
          if (e.name !== "NoModificationAllowedError" || signal.aborted) throw e;
          await new Promise((r) => setTimeout(r, 50));
        }
    }
    const [data, ...logs] = handles;
    const store = new Store({ data, logs });
    [fs, server] = [store, new Server(store)];
    const look = async () => {
      const { quota, usage } = await navigator.storage.estimate();
      store.free = quota - usage;
    };
    await look();
    const timer = setInterval(() => {
      try {
        store.flush();
      } catch (e) {
        console.error("jarvis: files:", e);
      }
      look();
    }, FLUSH);
    calls.close = () => {
      clearInterval(timer);
      calls.message = () => Promise.reject(new Error("the files are closed"));
      store.close();
    };
    calls.remove = async () => {
      calls.close();
      await (await jarvisDirectory()).removeEntry(name, { recursive: true });
    };
    calls.archive = () => {
      // In pieces of a size that browsers put on the disk.
      const parts = [];
      let [some, size] = [[], 0];
      for (const piece of tar(store)) {
        some.push(piece);
        if ((size += piece.length) > 1 << 24) parts.push(new Blob(some)), ([some, size] = [[], 0]);
      }
      return new Blob([...parts, ...some], { type: "application/x-tar" });
    };
    calls.usage = () => {
      const { blockSize, blocks, free, files } = store.statfs();
      return { bytes: (blocks - free) * blockSize, files: files - 1 };
    };
  },
  /** Removes them unopened: they may be damaged. */
  async discard({ name }) {
    await navigator.locks.request(`jarvis files ${name}`, { ifAvailable: true }, async (lock) => {
      if (!lock) throw new Error("another tab has them open");
      await (await jarvisDirectory(true)).removeEntry(name, { recursive: true });
    });
  },
  /** Directories that the user picks. */
  folders() {
    fs = new Folders((unsaved, error) => postMessage({ type: "unsaved", unsaved, error }));
    server = new Server(fs);
    calls.add = ({ name, handle, readOnly }) => fs.add(name, handle, readOnly);
    calls.forget = ({ name }) => fs.forget(name);
    calls.save = () => fs.sync(fs.root);
  },
  message: (message) => server.handle(message),
};
async function jarvisDirectory(create) {
  return (await navigator.storage.getDirectory()).getDirectoryHandle("jarvis", { create });
}

// One after the other: the guest's messages have to be, and it does no harm to the rest.
let last = Promise.resolve();
onmessage = ({ data: { id, call, argument } }) => {
  last = last.then(async () => {
    try {
      const result = await calls[call](argument);
      postMessage({ id, result }, call === "message" ? [result.buffer] : []);
    } catch (e) {
      postMessage({ id, error: e?.message || String(e), name: e?.name });
    }
  });
};
