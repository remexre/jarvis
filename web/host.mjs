// Starts a machine and the workers of its JavaScript processes. Works in a page
// and in Node. The page has to be cross-origin isolated: web/serve.mjs sends the
// headers for that, and web/isolate.mjs does without.
import { ioError } from "./mount.mjs";
import * as P from "./protocol.mjs";
import { PageServer } from "./page.mjs";
import { startWorker } from "./platform.mjs";

/** The last two are for init's environment. */
export const BOOTARGS = "console=hvc0 earlycon=sbi panic=-1 TERM=xterm-256color COLORTERM=truecolor";

export class Machine {
  /** Resolves when the machine has stopped, to { code } or { error }, and more. */
  stopped;
  /**
   * Resolves when there is nothing left to compile before it runs, to how many functions
   * that has been.
   */
  compiled;
  #control = new SharedArrayBuffer(P.CONTROL_BYTES);
  #words = new Int32Array(this.#control);
  #worker;
  /** Workers in use, by process, and one that has loaded already. */
  #procs = new Map();
  #spare;
  #page;
  #done;

  /**
   * @param {object} o
   * @param {WebAssembly.Module} o.wasm
   * @param {{firmware, kernel, initrd, profile?}} o.images bytes: see docs/embedding.md
   * @param {{name, size, read}[]} [o.disks] read-only disks: see web/disk.mjs
   * @param {{tag, request}[]} [o.mounts] file systems: see web/mount.mjs
   * @param {{cols: number, rows: number}} [o.size] of the console
   * @param {(data: Uint8Array) => void} [o.onConsole]
   * @param {(why: {code?, error?, steps?, ms?, busy?}) => void} [o.onStop]
   * @param {object} [o.page] what the page offers to programs, for expose()
   * @param {(error, path: string) => void} [o.onPageError] an error in a function of
   *   a file, of which the program sees only a number. Goes to the browser's console
   *   if left out.
   * @param {boolean} [o.ahead] whether to compile programs before they run, while the guest
   *   is idle, if their disk has a `cached`
   */
  constructor({ wasm, images, disks = [], mounts = [], args = "", ramMiB = 256, size = { cols: 80, rows: 24 }, onConsole = () => {}, onStop = () => {}, onSpawn = () => {}, page = {}, onPageError, ahead = true }) {
    this.#page = new PageServer((m) => this.#post(m), onPageError);
    this.expose(page);
    let over = false;
    let stopped;
    this.stopped = new Promise((f) => (stopped = f));
    let compiled;
    this.compiled = new Promise((f) => (compiled = f));
    const done = (why) => {
      if (over) return;
      over = true;
      this.terminate();
      onStop(why);
      stopped(why);
    };
    this.#done = done;
    this.#worker = startWorker(
      new URL("./machine.mjs", import.meta.url),
      (m) => {
        if (m.type === "console") onConsole(m.data);
        else if (m.type === "spawn") onSpawn(), this.#spawn(m);
        else if (m.type === "exit") this.#exit(m.id);
        else if (m.type === "page") this.#page.handle(m);
        else if (m.type === "disk") this.#read(disks, m);
        else if (m.type === "mount") this.#request(mounts, m);
        else if (m.type === "ahead") this.#ahead(disks, m);
        else if (m.type === "compiled") compiled(m.functions);
        else if (m.type === "stopped") done(m);
      },
      (error) => done({ error: String(error) }),
    );
    const early = ahead && disks.some((d) => d.cached);
    if (!early) compiled(0);
    this.#worker.postMessage({ type: "boot", wasm, images, ramMiB, console: size, disks: disks.map(({ name, size }) => ({ name, size })), mounts: mounts.map((m) => m.tag), sab: this.#control, ahead: early, args: `${BOOTARGS} now=${Date.now() / 1000} ${args}`.trim() });
    this.#spare = this.#proc();
  }

  #post(m) {
    Atomics.add(this.#words, P.MESSAGES, 1);
    this.#worker.postMessage(m);
    Atomics.add(this.#words, P.BELL, 1);
    Atomics.notify(this.#words, P.BELL);
  }
  /** Console input, bytes or text. */
  type(data) {
    if (typeof data === "string") data = new TextEncoder().encode(data);
    this.#post({ type: "type", data });
  }
  /** Tells the guest that its console has another size. */
  resize({ cols, rows }) {
    this.#post({ type: "resize", size: { cols, rows } });
  }
  /** Pulls the plug. `stopped` resolves when it has. */
  stop() {
    this.#post({ type: "stop" });
  }
  /** Ends everything at once, whether or not the machine still answers. */
  terminate() {
    this.#page.end();
    this.#worker.terminate();
    this.#spare?.worker.terminate();
    this.#spare = undefined;
    for (const p of this.#procs.values()) p.life.abort(), p.worker.terminate();
    this.#procs.clear();
    this.#done({});
  }
  /**
   * Offers something to programs: `expose(path, thing)`, or `expose({ name: thing,
   * ... })` for several. It appears under /page. docs/embedding.md says what a thing
   * can be. Returns a function that takes it back.
   */
  expose(path, thing) {
    if (typeof path === "string") return this.#page.expose(path, thing);
    const undo = Object.entries(path).map(([k, v]) => this.#page.expose(k, v));
    return () => undo.forEach((f) => f());
  }
  /** Takes back what is at a path. Returns whether there was anything. */
  withdraw(path) {
    return this.#page.withdraw(path);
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

  /** Reads for compiling programs before they run, which is not worth a download. */
  async #ahead(disks, { disk, offset, length }) {
    const data = await disks[disk].cached?.(offset, length).catch(() => undefined);
    this.#post({ type: "ahead", data });
  }

  /** Passes on a 9P message. */
  async #request(mounts, { mount, id, message }) {
    const answer = await mounts[mount].request(message).catch((e) => (console.error(`jarvis: ${mounts[mount].tag}:`, e), ioError(message)));
    this.#post({ type: "mount", mount, id, answer });
  }

  #proc() {
    const p = { life: new AbortController() };
    const fail = (e) => {
      p.failed = String(e?.message ?? e);
      if (p.id) this.#post({ type: "crash", id: p.id, message: p.failed });
    };
    p.worker = startWorker(new URL("./proc.mjs", import.meta.url), (m) => m.type === "take" && this.#take(p, m), fail);
    return p;
  }
  /** A process redeems the ticket that it read from the file of an object(). */
  async #take(p, { ticket, n }) {
    try {
      const { value, moved } = await this.#page.take(ticket, p.life.signal);
      p.worker.postMessage({ type: "given", n, value }, moved);
    } catch (e) {
      p.worker.postMessage({ type: "given", n, error: String(e?.message ?? e) });
    }
  }
  #spawn({ id, sab }) {
    const p = this.#spare ?? this.#proc();
    p.id = id;
    if (p.failed) this.#post({ type: "crash", id, message: p.failed });
    p.worker.postMessage({ type: "start", sab, control: this.#control });
    this.#procs.set(id, p);
    this.#spare = this.#proc();
  }
  #exit(id) {
    const p = this.#procs.get(id);
    this.#procs.delete(id);
    if (p) p.id = undefined; // its end is no news now
    p?.life.abort();
    p?.worker.terminate();
  }
}
