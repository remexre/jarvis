// Starts a machine and the workers of its JavaScript processes. Works in a page
// and in Node. The page has to be cross-origin isolated: web/serve.js sends the
// headers for that, and web/jarvis/isolate.js does without.
import { ioError } from "./mount.js";
import * as P from "./protocol.js";
import { PageServer } from "./page.js";
import { Jobs } from "./exec.js";
import { isNode, listen, Worker } from "./platform.js";

/** @import { ConsoleSize, ExecOptions, ExecResult, GuestProcess, GuestTerminal, MachineOptions, Offered, SpawnOptions, Stopped, TerminalLike, TerminalOptions } from "./types.js" */

/** All of a stream. @returns {Promise<Uint8Array<ArrayBuffer>>} */
async function bytesOfStream(stream) {
  const parts = [];
  for await (const p of stream) parts.push(p);
  return new Uint8Array(await new Blob(parts).arrayBuffer());
}

/** The last two are for init's environment. */
export const BOOTARGS = "console=hvc0 earlycon=sbi panic=-1 TERM=xterm-256color COLORTERM=truecolor";

/**
 * A machine that runs. boot() makes one, which see. All of the constructor's options are boot()'s,
 * but for the first three.
 */
export class Machine {
  /** Resolves when the machine has stopped. @type {Promise<Stopped>} */
  stopped;
  /**
   * Resolves when the guest has started and runs what exec() is asked for. There is no need to wait
   * for it.
   * @type {Promise<void>}
   */
  ready;
  /**
   * Resolves when there is nothing left to compile before it runs, to how many functions that has been.
   * @type {Promise<number>}
   */
  compiled;
  #control = new SharedArrayBuffer(P.CONTROL_BYTES);
  #words = new Int32Array(this.#control);
  #worker;
  /** Workers in use, by process, and one that has loaded already. */
  #procs = new Map();
  #spare;
  #page;
  #jobs = new Jobs();
  #done;

  /** @param {MachineOptions} o */
  constructor({
    wasm, images, disks = [], mounts = [], args = "", ramMiB = 256, size = { cols: 80, rows: 24 },
    onConsole = () => {}, onStop = () => {}, onSpawn = () => {}, page = {}, onPageError, ahead = true, jsProcesses = true,
  }) {
    this.#page = new PageServer((m) => this.#post(m), onPageError);
    this.#page.expose(".exec", this.#jobs.offer());
    this.expose(page);
    this.ready = this.#jobs.ready;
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
    this.#worker = listen(
      new Worker(new URL("./machine.js", import.meta.url), { type: "module" }),
      "machine.js",
      (m) => {
        if (m.type === "console") onConsole(m.data);
        else if (m.type === "spawn") jsProcesses ? (onSpawn(), this.#spawn(m)) : this.#post({ type: "crash", id: m.id, message: "this machine has no JavaScript processes" });
        else if (m.type === "exit") this.#exit(m.id);
        else if (m.type === "page") this.#page.handle(m);
        else if (m.type === "disk") this.#read(disks, m);
        else if (m.type === "mount") this.#request(mounts, m);
        else if (m.type === "ahead") this.#ahead(disks, m);
        else if (m.type === "compiled") compiled(m.functions);
        else if (m.type === "stopped") {
          const { code, error, steps, ms, busy } = m;
          done({ code, error, steps, ms, busy });
        }
      },
      (error) => done({ error: String(error) }),
    );
    const early = ahead && disks.some((d) => d.cached);
    if (!early) compiled(0);
    this.#worker.postMessage({ type: "boot", wasm, images, ramMiB, console: size, disks: disks.map(({ name, size }) => ({ name, size })), mounts: mounts.map((m) => m.tag), sab: this.#control, ahead: early, args: `${BOOTARGS} now=${Date.now() / 1000} ${args}`.trim() });
    // Under Node there may be many machines, of which few have JavaScript processes.
    if (!isNode && jsProcesses) this.#spare = this.#proc();
  }

  /**
   * Runs a command in the guest, by itself and not at the console, and waits for it to end. A
   * string is a command for the shell, and an array a program with its arguments.
   * @param {string | string[]} command
   * @param {ExecOptions} [options]
   * @returns {Promise<ExecResult>} how it ended and what it wrote. That it failed is no error:
   *   look at `code`. It is one if the program cannot start, or the machine stops
   */
  exec(command, options) {
    return this.#jobs.exec(command, options);
  }
  /**
   * The same for one to talk to while it runs.
   * @param {string | string[]} command
   * @param {SpawnOptions} [options]
   * @returns {GuestProcess}
   */
  spawn(command, options) {
    return this.#jobs.spawn(command, options);
  }
  /**
   * Runs a program in a terminal of its own, beside the console and all others: the user's login
   * shell, if nothing else is said. Resolves when it runs, and fails if it cannot start.
   * @param {TerminalLike} terminal where it is to show, and what types at it
   * @param {TerminalOptions} [options]
   * @returns {Promise<GuestTerminal>}
   */
  openTerminal(terminal, options) {
    return this.#jobs.openTerminal(terminal, options);
  }
  /**
   * What is in a file of the guest.
   * @param {string} path
   * @param {{ user?: string }} [options] who reads it: root, if left out
   * @returns {Promise<Uint8Array<ArrayBuffer>>}
   */
  async readFile(path, { user = "root" } = {}) {
    const p = this.spawn(["cat", "--", path], { user, cwd: "/" });
    p.stdin.end();
    const [bytes, error, { code }] = await Promise.all([bytesOfStream(p.stdout), bytesOfStream(p.stderr), p.exited]);
    if (code !== 0) throw new Error(new TextDecoder().decode(error).trim() || `${path}: cannot be read`);
    return bytes;
  }
  /**
   * Makes or overwrites a file in the guest, and the directories on the way to it.
   * @param {string} path
   * @param {string | ArrayBuffer | ArrayBufferView} data
   * @param {{ user?: string, mode?: number }} [options] whom it is to belong to, `user` if left
   *   out, and its permissions, such as 0o755
   */
  async writeFile(path, data, { user, mode } = {}) {
    const script = 'mkdir -p -- "$(dirname -- "$1")" && cat >"$1"' + (mode === undefined ? "" : ` && chmod ${mode.toString(8)} -- "$1"`);
    const p = this.spawn(["/bin/sh", "-c", script, "sh", path], { user });
    p.stdin.write(data);
    p.stdin.end();
    const [error, { code }] = await Promise.all([bytesOfStream(p.stderr), p.exited]);
    if (code !== 0) throw new Error(new TextDecoder().decode(error).trim() || `${path}: cannot be written`);
  }

  #post(m) {
    Atomics.add(this.#words, P.MESSAGES, 1);
    this.#worker.postMessage(m);
    Atomics.add(this.#words, P.BELL, 1);
    Atomics.notify(this.#words, P.BELL);
  }
  /** Console input. @param {string | Uint8Array} data */
  type(data) {
    if (typeof data === "string") data = new TextEncoder().encode(data);
    this.#post({ type: "type", data });
  }
  /** Tells the guest that its console has another size. @param {ConsoleSize} size */
  resize({ cols, rows }) {
    this.#post({ type: "resize", size: { cols, rows } });
  }
  /** Pulls the plug. `stopped` resolves when it has. */
  stop() {
    this.#post({ type: "stop" });
  }
  /** Ends everything at once, whether or not the machine still answers. */
  terminate() {
    this.#jobs.end();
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
   * @overload
   * @param {string} path
   * @param {Offered} thing
   * @returns {() => void}
   */
  /**
   * @overload
   * @param {Record<string, Offered>} things
   * @returns {() => void}
   */
  /**
   * @param {string | Record<string, Offered>} path
   * @param {Offered} [thing]
   */
  expose(path, thing) {
    if (typeof path === "string") return this.#page.expose(path, thing);
    const undo = Object.entries(path).map(([k, v]) => this.#page.expose(k, v));
    return () => undo.forEach((f) => f());
  }
  /**
   * Takes back what is at a path. Returns whether there was anything.
   * @param {string} path
   */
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
    p.worker = listen(new Worker(new URL("./proc.js", import.meta.url), { type: "module" }), "proc.js", (m) => m.type === "take" && this.#take(p, m), fail);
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
