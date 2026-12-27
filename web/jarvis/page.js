// What a page offers to the programs of the machine in it: files and commands
// under /page in the guest. docs/embedding.md documents it for whoever embeds
// jarvis. This runs in the page, beside its functions.
/** @import { Awaitable, CommandContext, Context, Feed, FileOptions, ObjectContext, ValueOptions } from "./types.js" */
/** @import { Offer as Offered } from "./types.js" */
import * as P from "./protocol.js";
import { ERRORS } from "./numbers.js";

// --- what can be offered -----------------------------------------------------

/** Something with a place in the tree. A plain function or object will do too. */
class Offer {
  kind = 0;
  mode = 0;
  /** @type {boolean | undefined} */ eager;
  constructor(kind, mode, fields) {
    Object.assign(this, { kind, mode }, fields);
  }
}

const some = (o, names, what) => {
  for (const k of Object.keys(o)) if (!names.includes(k)) throw new TypeError(`${what} has no ${k}`);
  for (const k of names) if (o[k] !== undefined && typeof o[k] !== "function") throw new TypeError(`${k} is not a function`);
  if (!names.some((k) => o[k])) throw new TypeError(`${what} needs ${names.join(" or ")}`);
};

/**
 * A file, byte for byte.
 * `get(context)` returns what a reader sees: text, bytes, a Blob, anything else
 * as JSON, a promise of one, or an async iterable or ReadableStream of them, for
 * a file that goes on. `set(text, context)` gets everything that was written, once,
 * when it is closed. `write(bytes, context)` gets it as it comes instead.
 * @param {FileOptions} o
 * @returns {Offered}
 */
export function file({ get, set, write, ...rest }) {
  some({ get, set, write, ...rest }, ["get", "set", "write"], "a file");
  if (set && write) throw new TypeError("a file has either set or write");
  return new Offer(P.STREAM, (get ? 0o444 : 0) | (set || write ? 0o222 : 0), { get, set, write });
}

/**
 * One value, which is a line of text in the guest. The functions see no newline.
 * `set(text, context)` is called for every write, with everything written since the
 * file was opened, so that a program hears at once if it throws.
 * @param {ValueOptions} o
 * @returns {Offered}
 */
export function value({ get, set, ...rest }) {
  some({ get, set, ...rest }, ["get", "set"], "a value");
  const offer = /** @type {Offer} */ (file({
    get: get && (async (context) => line(await get(context))),
    set: set && ((text, context) => set(text.replace(/\n$/, ""), context)),
  }));
  offer.eager = true;
  return offer;
}

/**
 * A file that anybody can read as a stream of lines. Each reader gets what is
 * pushed from its first read on.
 * @returns {Feed}
 */
export function feed() {
  const queues = new Set();
  const offer = file({
    get({ signal }) {
      const q = new Queue(signal);
      queues.add(q);
      signal.addEventListener("abort", () => queues.delete(q));
      return q;
    },
  });
  return Object.assign(offer, { push: (item) => queues.forEach((q) => q.push(line(item))) });
}

/**
 * A file of the events of an EventTarget, a line for each. `format(event)` makes
 * the line, or leaves the event out by returning undefined. It listens only while
 * somebody reads. `type` can be an array.
 * @template {Event} E
 * @param {EventTarget} target
 * @param {string | string[]} type
 * @param {(event: E) => unknown} [format]
 * @param {AddEventListenerOptions} [options]
 * @returns {Offered}
 */
export function events(target, type, format = (e) => e.type, options = {}) {
  return file({
    get({ signal }) {
      const q = new Queue(signal);
      const f = (e) => {
        const item = format(e);
        if (item !== undefined) q.push(line(item));
      };
      for (const t of [type].flat()) target.addEventListener(t, f, { ...options, signal });
      return q;
    },
  });
}

/**
 * A command with standard input and output: `f({ argv, cwd, env, pid, signal, stdin,
 * stdout, stderr })` returns its exit status, or nothing for 0. A plain function
 * is a simpler command: it gets the arguments, and what it returns is printed.
 * @param {(context: CommandContext) => Awaitable<number | void>} f
 * @returns {Offered}
 */
export function command(f) {
  if (typeof f !== "function") throw new TypeError("a command is a function");
  return new Offer(P.COMMAND, 0o555, { main: f });
}

/**
 * A JavaScript object for a JavaScript process, which gets it by
 * `await sys.page.take(name)`. It is copied as postMessage() does, and `f` can call
 * `transfer(x)`, which returns x, for what has to move.
 * @param {(context: ObjectContext) => unknown} f
 * @returns {Offered}
 */
export function object(f) {
  if (typeof f !== "function") throw new TypeError("an object is offered by a function that returns it");
  return new Offer(P.STREAM, 0o444, { object: f });
}

/**
 * For jarvis itself: a file on which messages go both ways, once a process has asked for that with
 * an ioctl(). `f(send)` is called for each, and returns `{ message(bytes), close() }`.
 */
export const channel = (f) => new Offer(P.COMMAND, 0o500, { channel: f });
/** And a directory that only root can look into. Functions in it are files to read, as in file(). */
export const privately = (entries) =>
  new Offer(P.DIR, 0o700, {
    entries: Object.entries(entries).map(([k, v]) => [k, typeof v === "function" ? new Offer(P.STREAM, 0o400, { get: v }) : v]),
  });

const offerOf = (x, path) => {
  if (x instanceof Offer) return x;
  if (typeof x === "function") return new Offer(P.COMMAND, 0o555, { call: x });
  const proto = typeof x === "object" && x !== null ? Object.getPrototypeOf(x) : undefined;
  if (proto === Object.prototype || proto === null) return new Offer(P.DIR, 0o755, { entries: Object.entries(x) });
  throw new TypeError(`${path}: expected a function, an object of more, or file(), value(), command() and so on`);
};

// --- data ----------------------------------------------------------------------

const encoder = new TextEncoder();
const isBytes = (v) => ArrayBuffer.isView(v) || v instanceof ArrayBuffer;
/** Text or bytes. */
const plain = (v) =>
  v === undefined || v === null ? ""
  : typeof v === "string" || isBytes(v) ? v
  : typeof v === "object" ? JSON.stringify(v)
  : String(v);
const line = (v) => {
  const p = plain(v);
  return typeof p === "string" && p !== "" && !p.endsWith("\n") ? `${p}\n` : v === "" ? "\n" : p;
};
/** Of text, bytes, or anything as JSON. Always a copy. */
export const bytesOf = (v) => {
  const p = plain(v);
  return typeof p === "string" ? encoder.encode(p)
    : ArrayBuffer.isView(p) ? new Uint8Array(p.buffer, p.byteOffset, p.byteLength).slice()
    : new Uint8Array(p).slice();
};
const join = (parts) => {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  parts.reduce((at, p) => (all.set(p, at), at + p.length), 0);
  return all;
};

/** What a function returned, as an iterator of items, or undefined if it is one item. */
function iterate(v) {
  if (typeof v !== "object" || v === null) return undefined;
  if (typeof Blob !== "undefined" && v instanceof Blob) v = v.stream();
  if (typeof v.getReader === "function") {
    const r = v.getReader();
    return { next: () => r.read(), return: () => r.cancel() };
  }
  if (v[Symbol.asyncIterator]) return v[Symbol.asyncIterator]();
  return typeof v.next === "function" ? v : undefined;
}

/** Ends an iterator when the signal says so, also if that was a while ago. */
function endWith(signal, items) {
  const end = () => void Promise.resolve(items.return?.()).catch(() => {});
  if (signal.aborted) end();
  else signal.addEventListener("abort", end);
}

/** Items for one reader, until it is gone. */
class Queue {
  #items = [];
  #wake = () => {};
  #over = false;
  constructor(signal) {
    const end = () => ((this.#over = true), this.#wake());
    if (signal.aborted) end();
    else signal.addEventListener("abort", end);
  }
  push(item) {
    this.#items.push(item);
    this.#wake();
  }
  [Symbol.asyncIterator]() {
    return this;
  }
  async next() {
    while (!this.#items.length && !this.#over) await new Promise((f) => (this.#wake = () => f(undefined)));
    return this.#over ? { done: true } : { done: false, value: this.#items.shift() };
  }
}

const DOM_ERRORS = {
  NotAllowedError: "EACCES", SecurityError: "EACCES", NotFoundError: "ENOENT", QuotaExceededError: "ENOSPC",
  TimeoutError: "ETIMEDOUT", NotSupportedError: "EOPNOTSUPP", AbortError: "EINTR",
};
const codeOf = (e) => (typeof e?.code === "string" && e.code in ERRORS ? e.code : DOM_ERRORS[e?.name]);

// --- open files ------------------------------------------------------------------

/** An open file, until close(). `reply(what, ret, data, last)` answers a request. */
class Open {
  controller = new AbortController();
  constructor(entry, { how, pid }, reply, server) {
    this.entry = entry;
    this.how = how;
    this.pid = pid;
    this.answer = reply;
    this.server = server;
    this.offer = entry.offer;
    this.context = { signal: this.controller.signal, pid };
    /** Requests that have no answer yet. */
    this.waiting = new Set();
  }
  reply(what, ret, data, last) {
    if (this.waiting.delete(what)) this.answer(what, ret, data, last);
  }
  request(what, data) {
    this.waiting.add(what);
    if (this.gone) return this.reply(what, -ERRORS.ENODEV);
    this[what](data);
  }
  /** Answers with an error. */
  fail(what, e) {
    const code = codeOf(e);
    if (!code && !this.context.signal.aborted) this.server.onError(e, `/page/${pathOf(this.entry)}`);
    this.reply(what, -ERRORS[code ?? "EIO"]);
  }
  /** The page took back what it offered. */
  withdraw() {
    this.gone = true;
    for (const what of [...this.waiting]) this.reply(what, -ERRORS.ENODEV);
    this.close();
  }
  close() {
    this.controller.abort(new DOMException("the process has closed it", "AbortError"));
  }
}

class Stream extends Open {
  #items; // an iterator of what get() returned
  #single; // there is only one
  #rest; // bytes of an item that did not fit
  #parts = []; // for set()
  #before; // what `>>` adds to
  #current = false; // set() has had all of it
  #writes = Promise.resolve();
  #failed;
  #committing = false;

  async read() {
    try {
      const data = await this.#next();
      this.reply("read", data.length, data, this.#single && !this.#rest.length);
    } catch (e) {
      this.#items = [].values(); // the end, from now on
      this.fail("read", e);
    }
  }
  async #next() {
    if (!this.#items) {
      // Whoever reads after a write sees it, even if set() takes its time.
      await this.entry.settled;
      const v = this.offer.object ? this.server.ticket(this) : await this.offer.get(this.context);
      this.#items = iterate(v);
      this.#single = !this.#items;
      this.#items ??= [v].values();
      endWith(this.context.signal, this.#items);
    }
    while (!this.#rest?.length) {
      const { done, value } = await this.#items.next();
      if (done) return new Uint8Array();
      this.#rest = bytesOf(value);
    }
    const data = this.#rest.slice(0, P.HALF);
    this.#rest = this.#rest.subarray(P.HALF);
    return data;
  }

  write(data) {
    if (this.offer.set) {
      this.#parts.push(data);
      this.#current = false;
      if (!this.offer.eager) return this.reply("write", data.length);
      return void this.#set().then(
        () => this.reply("write", data.length),
        (e) => (this.#parts.pop(), this.fail("write", e)),
      );
    }
    this.#writes = this.#writes.then(async () => {
      if (!this.#failed) await this.offer.write(data, this.context);
    }).catch((e) => void (this.#failed = e));
    this.#writes.then(() => (this.#failed ? this.fail("write", this.#failed) : this.reply("write", data.length)));
  }
  /** No more will be written, unless the file stays open in some odd way. */
  commit() {
    if (!this.offer.set) return void this.#writes.then(() => (this.#failed ? this.fail("commit", this.#failed) : this.reply("commit", 0)));
    if (this.#current) return this.reply("commit", 0);
    this.#committing = true;
    this.#set().then(() => this.reply("commit", 0), (e) => this.fail("commit", e))
      .finally(() => ((this.#committing = false), this.closed && super.close()));
  }
  /** Calls set(), after any that others are waiting for. */
  #set() {
    this.#current = true;
    const done = this.entry.settled.then(async () => {
      if (this.how & P.HOW_APPEND && this.offer.get && !this.#before) {
        let v = await this.offer.get(this.context);
        if (typeof Blob !== "undefined" && v instanceof Blob) v = await v.arrayBuffer();
        // Of a file that goes on, there is no old text.
        this.#before = iterate(v) ? new Uint8Array() : bytesOf(v);
      }
      const bytes = join([this.#before ?? new Uint8Array(), ...this.#parts]);
      await this.offer.set(new TextDecoder().decode(bytes), { ...this.context, bytes });
    });
    this.entry.settled = done.catch(() => {});
    return done;
  }
  close() {
    this.closed = true;
    // The process may well be gone before set() is done.
    if (!this.#committing) super.close();
  }
}

/** One call of a command: messages both ways. */
class Call extends Open {
  #out = []; // { data, taken, last }
  #reading = false;
  #in = []; // standard input that has come
  #input = () => {};
  #json; // what has come of the arguments, for a call from JavaScript
  #started = false;

  read() {
    this.#reading = true;
    this.#pass();
  }
  #pass() {
    if (!this.#reading || !this.#out.length) return;
    this.#reading = false;
    const { data, taken, last } = this.#out.shift();
    this.reply("read", data.length, data, last);
    taken();
  }
  /** Resolves when somebody has read it. */
  #put(data, last = false) {
    if (this.context.signal.aborted) return Promise.reject(this.context.signal.reason);
    return new Promise((taken) => {
      this.#out.push({ data, taken, last });
      this.#pass();
    });
  }
  #send(type, data = new Uint8Array()) {
    return this.#put(join([encoder.encode(type), data]));
  }
  async #sendAll(type, bytes) {
    for (let at = 0; at < bytes.length; at += P.HALF - 1) await this.#send(type, bytes.subarray(at, at + P.HALF - 1));
  }

  write(data) {
    this.reply("write", data.length);
    const type = String.fromCharCode(data[0]);
    if (this.#started && type === P.INPUT) return this.#in.push(data.subarray(1)), this.#input();
    if (this.#started) return;
    if (!this.#json && type === P.RUN) return (this.#started = true), void this.#run(data.subarray(1));
    if (!this.#json && type !== P.CALL) return;
    // JSON may take several writes. Its length comes first.
    this.#json = join([this.#json ?? new Uint8Array(), data]);
    const length = new DataView(this.#json.buffer).getUint32(1, true);
    if (this.#json.length < 5 + length) return;
    this.#started = true;
    this.#callJson(this.#json.subarray(5));
  }
  commit() {
    this.reply("commit", 0);
  }

  async #callJson(json) {
    let type = P.RESULT;
    let result;
    try {
      if (!this.offer.call) throw new TypeError("this command reads and writes streams: use sys.spawn()");
      const v = await this.offer.call(...JSON.parse(new TextDecoder().decode(json)));
      if (iterate(v)) throw new TypeError("this command returns a stream: use sys.spawn()");
      result = JSON.stringify(v);
    } catch (e) {
      type = P.THROWN;
      result = JSON.stringify({ name: String(e?.name ?? "Error"), message: String(e?.message ?? e), code: codeOf(e) });
    }
    try {
      const all = encoder.encode(type + (result ?? ""));
      for (let at = 0; at < all.length; at += P.HALF) await this.#put(all.slice(at, at + P.HALF), at + P.HALF >= all.length);
    } catch {
      // Nobody is there to hear it.
    }
  }

  async #run(message) {
    const [cwd, count, ...rest] = new TextDecoder().decode(message).split("\0").slice(0, -1);
    const argv = rest.slice(0, Number(count));
    const env = Object.fromEntries(rest.slice(Number(count)).map((s) => [s.slice(0, s.indexOf("=")), s.slice(s.indexOf("=") + 1)]));
    const { signal } = this.context;
    const out = (type, line) => ({
      write: (v) => {
        const p = this.#sendAll(type, bytesOf(line ? line(v) : v));
        p.catch(() => {}); // it is no news to a function that does not wait for it
        return p;
      },
    });
    const [stdout, stderr] = [out(P.OUTPUT), out(P.ERROR_OUTPUT)];
    let status = 0;
    try {
      if (this.offer.main) {
        status = await this.offer.main({ ...this.context, argv, cwd, env, stdin: this.#stdin(), stdout, stderr });
      } else {
        const v = await this.offer.call(...argv.slice(1));
        const items = iterate(v) ?? [v].values();
        endWith(signal, items);
        for (let i; !(i = await items.next()).done; ) await stdout.write(line(i.value));
      }
    } catch (e) {
      if (signal.aborted) return;
      status = 1;
      stderr.write(`${argv[0].replace(/.*\//, "")}: ${e?.message ?? e}\n`);
    }
    this.#send(P.EXIT, new Uint8Array([Number(status ?? 0)])).catch(() => {});
  }

  #stdin() {
    let over = false;
    const next = async () => {
      if (over) return { done: true };
      const { signal } = this.context;
      await this.#send(P.INPUT);
      while (!this.#in.length) {
        if (signal.aborted) throw signal.reason;
        await new Promise((f) => (this.#input = () => f(undefined)));
      }
      const value = this.#in.shift();
      over = !value.length;
      return over ? { done: true } : { done: false, value };
    };
    const stdin = { next, [Symbol.asyncIterator]: () => stdin };
    stdin.bytes = async () => {
      const parts = [];
      for await (const p of stdin) parts.push(p);
      return join(parts);
    };
    stdin.text = async () => new TextDecoder().decode(await stdin.bytes());
    stdin.lines = async function* () {
      const decoder = new TextDecoder();
      let text = "";
      for await (const p of stdin) {
        const lines = (text + decoder.decode(p, { stream: true })).split("\n");
        text = /** @type {string} */ (lines.pop());
        yield* lines;
      }
      if (text) yield text;
    };
    return stdin;
  }
  close() {
    super.close();
    this.#input();
  }
}

/** For channel(). */
class Channel extends Open {
  #out = [];
  #reading = false;
  #ends = this.offer.channel((m) => (this.#out.push(m), this.#pass()));
  #pass() {
    if (!this.#reading || !this.#out.length) return;
    this.#reading = false;
    const m = this.#out.shift();
    this.reply("read", m.length, m);
  }
  read() {
    this.#reading = true;
    this.#pass();
  }
  write(data) {
    this.reply("write", data.length);
    this.#ends.message(data);
  }
  commit() {
    this.reply("commit", 0);
  }
  close() {
    super.close();
    this.#ends.close();
  }
}

// --- the tree ----------------------------------------------------------------------

const pathOf = (e) => (e.parent?.parent ? `${pathOf(e.parent)}/${e.name}` : e.name);

/** Serves one machine. `post` sends it a message. */
export class PageServer {
  #post;
  #root = { id: 0, name: "", children: new Map() };
  #entries = new Map([[0, this.#root]]);
  #ids = 0;
  /** Changes that the guest has not been told of, and whether it can take them now. */
  #changes = [];
  #ready = false;
  #tree; // the channel that it listens on, if it is mounted
  /** Answers that wait until it has made the changes from before them. */
  #held = [];
  #open = new Map();
  #tickets = new Map();
  onError;

  constructor(post, onError = (e, path) => console.error(`${path}:`, e)) {
    this.#post = post;
    this.onError = onError;
  }

  /**
   * Offers something at a path, in place of what was there. Directories on the
   * way are made. Returns a function that takes it back.
   */
  expose(path, thing) {
    const names = path.split("/").filter((s) => s !== "");
    if (!names.length) throw new TypeError("a path has to name something");
    for (const s of names)
      if (s === "." || s === ".." || s.includes("\0") || encoder.encode(s).length > 255) throw new TypeError(`${path}: not a path`);
    const offer = offerOf(thing, path);
    const name = names.pop();
    let dir = this.#root;
    for (const s of names) {
      const next = dir.children.get(s) ?? this.#add(dir, s, new Offer(P.DIR, 0o755));
      if (!next.children) throw new TypeError(`${path}: ${s} is not a directory`);
      dir = next;
    }
    const check = (o, at) => o.entries?.forEach(([k, v]) => {
      if (!k || k.includes("/") || k === "." || k === "..") throw new TypeError(`${at}: ${JSON.stringify(k)} is not a name`);
      check(offerOf(v, `${at}/${k}`), `${at}/${k}`);
    });
    check(offer, path);
    if (dir.children.has(name)) this.#remove(dir.children.get(name));
    const entry = this.#add(dir, name, offer);
    this.#flush();
    return () => {
      if (this.#entries.get(entry.id) !== entry) return;
      this.#remove(entry);
      this.#flush();
    };
  }
  /** Takes back what is at a path. Returns whether there was anything. @returns {boolean} */
  withdraw(path) {
    let e = this.#root;
    for (const s of path.split("/").filter((s) => s !== "")) e = e?.children?.get(s);
    if (!e || e === this.#root) return false;
    this.#remove(e);
    this.#flush();
    return true;
  }

  #add(parent, name, offer) {
    /** @type {any} */
    const e = { id: ++this.#ids, name, parent, offer, settled: Promise.resolve() };
    if (offer.kind === P.DIR) e.children = new Map();
    parent.children.set(name, e);
    this.#entries.set(e.id, e);
    this.#changes.push([P.TREE_ADD, e]);
    offer.entries?.forEach(([k, v]) => this.#add(e, k, offerOf(v, k)));
    return e;
  }
  #remove(e) {
    e.parent.children.delete(e.name);
    this.#changes.push([P.TREE_REMOVE, e]);
    const forget = (x) => {
      this.#entries.delete(x.id);
      x.children?.forEach(forget);
      for (const f of this.#open.values()) if (f.entry === x) f.withdraw();
    };
    forget(e);
  }
  /** Tells the guest what has changed, if it is ready for that. */
  #flush(first = false) {
    if (!this.#ready || (!this.#changes.length && !first)) return;
    this.#ready = false;
    const data = new Uint8Array(P.WINDOW);
    const words = new Uint32Array(data.buffer);
    let at = 0;
    while (this.#changes.length) {
      const [op, e] = this.#changes[0];
      const name = op === P.TREE_ADD ? encoder.encode(e.name) : new Uint8Array();
      const size = 24 + Math.ceil(name.length / 4) * 4;
      if (at + size + 24 > data.length) break;
      words.set([op, e.id, op === P.TREE_ADD ? e.parent.id : 0, e.offer.kind, e.offer.mode, name.length], at / 4);
      data.set(name, at + 24);
      at += size;
      this.#changes.shift();
    }
    words[at / 4] = this.#changes.length ? P.TREE_MORE : P.TREE_END;
    this.#post({ type: "page-tree", id: this.#tree, data: data.subarray(0, at + 24) });
  }

  /** A message from web/jarvis/machine.js. */
  handle({ what, id, node, how, pid, data }) {
    if (what === "tree") {
      const first = this.#tree !== id;
      if (first) {
        // Mounted, maybe not for the first time.
        this.#tree = id;
        this.#changes = [];
        const list = (e) => e.children?.forEach((c) => (this.#changes.push([P.TREE_ADD, c]), list(c)));
        list(this.#root);
      }
      this.#ready = true;
      this.#flush(first);
      return this.#release();
    }
    if (what === "close" && id === this.#tree) {
      this.#tree = undefined;
      this.#ready = false;
      return this.#release();
    }
    let f = this.#open.get(id);
    if (what === "close") {
      this.#open.delete(id);
      return f?.close();
    }
    if (!f) {
      const entry = this.#entries.get(node);
      const reply = (what, ret, data, last) => {
        this.#held.push({ type: "page-reply", id, what, ret, data, last });
        this.#release();
      };
      // It can have gone between open() and now.
      if (!entry) return reply(what, -ERRORS.ENODEV);
      f = new (entry.offer.channel ? Channel : how & P.HOW_CALL ? Call : Stream)(entry, { how, pid }, reply, this);
      this.#open.set(id, f);
    }
    f.request(what, data);
  }

  #release() {
    if (this.#ready || this.#tree === undefined) for (const m of this.#held.splice(0)) this.#post(m);
  }

  /** For object(): text that is worth the object for as long as the file is open. */
  ticket(f) {
    const t = globalThis.crypto.randomUUID();
    this.#tickets.set(t, f);
    f.context.signal.addEventListener("abort", () => this.#tickets.delete(t));
    return t;
  }
  /** What a ticket is for, and what has to be transferred. `signal` ends with the process. */
  async take(ticket, signal) {
    const f = this.#tickets.get(ticket);
    if (!f) throw new Error("it is no longer offered");
    this.#tickets.delete(ticket);
    const moved = [];
    const transfer = (x) => (moved.push(x), x);
    return { value: await f.offer.object({ signal, pid: f.pid, transfer }), moved };
  }
  /** The machine has stopped. */
  end() {
    for (const f of this.#open.values()) f.close();
    this.#open.clear();
    this.#ready = false;
  }
}
