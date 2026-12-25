// Starts a machine and the workers of its JavaScript processes. Works in a page
// and in Node. The page has to be cross-origin isolated: web/serve.mjs sends the
// headers for that.
import { ioError } from "./mount.mjs";
import * as P from "./protocol.mjs";
import { startWorker } from "./platform.mjs";

/** The last two are for init's environment. */
export const BOOTARGS = "console=hvc0 earlycon=sbi panic=-1 TERM=xterm-256color COLORTERM=truecolor";

export class Machine {
  #control = new SharedArrayBuffer(P.CONTROL_BYTES);
  #words = new Int32Array(this.#control);
  #worker;
  /** Workers in use, by process, and one that has loaded already. */
  #procs = new Map();
  #spare;

  /**
   * @param {object} o
   * @param {WebAssembly.Module} o.wasm
   * @param {{firmware, kernel, initrd}} o.images bytes
   * @param {{name, size, read}[]} [o.disks] read-only disks: see web/disk.mjs
   * @param {{tag, request}[]} [o.mounts] file systems: see web/mount.mjs
   * @param {{cols: number, rows: number}} [o.size] of the console
   * @param {(data: Uint8Array) => void} [o.onConsole]
   * @param {(why: {code?, error?, steps?, ms?, busy?}) => void} [o.onStop]
   */
  constructor({ wasm, images, disks = [], mounts = [], args = "", ramMiB = 128, size = { cols: 80, rows: 24 }, onConsole = () => {}, onStop = () => {}, onSpawn = () => {} }) {
    let over = false;
    const done = (why) => {
      if (over) return;
      over = true;
      this.terminate();
      onStop(why);
    };
    this.#worker = startWorker(
      new URL("./machine.mjs", import.meta.url),
      (m) => {
        if (m.type === "console") onConsole(m.data);
        else if (m.type === "spawn") onSpawn(), this.#spawn(m);
        else if (m.type === "exit") this.#exit(m.id);
        else if (m.type === "disk") this.#read(disks, m);
        else if (m.type === "mount") this.#request(mounts, m);
        else if (m.type === "stopped") done(m);
      },
      (error) => done({ error: String(error?.stack ?? error) }),
    );
    this.#worker.postMessage({ type: "boot", wasm, images, ramMiB, console: size, disks: disks.map(({ name, size }) => ({ name, size })), mounts: mounts.map((m) => m.tag), sab: this.#control, args: `${BOOTARGS} ${args}`.trim() });
    this.#spare = this.#proc();
  }

  #post(m) {
    Atomics.add(this.#words, P.MESSAGES, 1);
    this.#worker.postMessage(m);
    Atomics.add(this.#words, P.BELL, 1);
    Atomics.notify(this.#words, P.BELL);
  }
  /** Console input. */
  type(data) {
    this.#post({ type: "type", data });
  }
  /** Tells the guest that its console has another size. */
  resize({ cols, rows }) {
    this.#post({ type: "resize", size: { cols, rows } });
  }
  /** Pulls the plug. */
  stop() {
    this.#post({ type: "stop" });
  }
  /** Ends everything at once. */
  terminate() {
    this.#worker.terminate();
    this.#spare?.worker.terminate();
    this.#spare = undefined;
    for (const p of this.#procs.values()) p.worker.terminate();
    this.#procs.clear();
  }
  /** How many JavaScript processes there are. */
  get processes() {
    return this.#procs.size;
  }

  /** Reads for the guest. A failure is an I/O error there. */
  async #read(disks, { disk, id, offset, length }) {
    const data = await disks[disk].read(offset, length).catch((e) => (console.error(`jarvis: ${disks[disk].name}:`, e), new Uint8Array()));
    this.#post({ type: "disk", disk, id, data });
  }

  /** Passes on a 9P message. */
  async #request(mounts, { mount, id, message }) {
    const answer = await mounts[mount].request(message).catch((e) => (console.error(`jarvis: ${mounts[mount].tag}:`, e), ioError(message)));
    this.#post({ type: "mount", mount, id, answer });
  }

  #proc() {
    const p = {};
    const fail = (e) => {
      p.failed = String(e?.message ?? e);
      if (p.id) this.#post({ type: "crash", id: p.id, message: p.failed });
    };
    p.worker = startWorker(new URL("./proc.mjs", import.meta.url), () => {}, fail);
    return p;
  }
  #spawn({ id, sab }) {
    const p = this.#spare ?? this.#proc();
    p.id = id;
    if (p.failed) this.#post({ type: "crash", id, message: p.failed });
    p.worker.postMessage({ sab, control: this.#control });
    this.#procs.set(id, p);
    this.#spare = this.#proc();
  }
  #exit(id) {
    const p = this.#procs.get(id);
    this.#procs.delete(id);
    if (p) p.id = undefined; // its end is no news now
    p?.worker.terminate();
  }
}
