// Runs programs in the guest from outside, for Machine.exec(), spawn() and openTerminal():
// docs/embedding.md. /bin/pageexec (linux/js/pageexec.c) is the other end. It reads the numbers of
// jobs from one file of /page/.exec, and for each has a channel, on which it says
//
//   J number      which job this is for
//   1 bytes, 2 bytes   what the program wrote to standard output and error
//   0             that it can take a piece of input, and `c` that the program takes no more
//   x how value   that it has ended: 0 and a status, or 1 and a signal
//   ! text        that it could not start
//
// and hears
//
//   R size \0 user \0 directory \0 shell? \0 count \0 arguments... environment...
//                 with a size, such as "80 24", in a terminal of its own, and without arguments,
//                 a login shell
//   0 bytes       a piece of input, or its end if there is nothing in it
//   k number      a signal
//   z size        that the terminal has another size
//   s number      that so many more bytes of a terminal's output have been shown
//   h             that the terminal is gone
//   x             that the last message has arrived
/** @import { ConsoleSize, ExecOptions, ExecResult, GuestProcess, GuestTerminal, SpawnOptions, TerminalLike, TerminalOptions } from "./types.js" */
import { SIGNALS } from "./numbers.js";
import { bytesOf, channel, privately } from "./page.js";

/** The most of one message. */
const PIECE = 31 << 10;
/** Say what a terminal has shown when it is this much. The guest waits at four times that. */
const SHOWN = 32 << 10;
/** Each job takes a channel, of which the machine has 64. */
const AT_ONCE = 48;
const NAMES = Object.fromEntries(Object.entries(SIGNALS).map(([name, n]) => [n, name]));
const encoder = new TextEncoder();

/** @param {ConsoleSize} size */
const sizeOf = ({ cols, rows }) => `${cols} ${rows}`;

/** A stream of bytes that keeps what nobody has read yet. */
class Output {
  #parts = /** @type {Uint8Array[]} */ ([]);
  #wake = () => {};
  #over = false;
  #taken;
  /** @param {(length: number) => void} [taken] hears of what has been read, once more is wanted */
  constructor(taken = () => {}) {
    this.#taken = taken;
  }
  /** @param {Uint8Array} bytes */
  push(bytes) {
    this.#parts.push(bytes);
    this.#wake();
  }
  end() {
    this.#over = true;
    this.#wake();
  }
  async *[Symbol.asyncIterator]() {
    for (;;) {
      const next = this.#parts.shift();
      if (next) {
        yield next;
        this.#taken(next.length);
      } else if (this.#over) return;
      else await new Promise((f) => (this.#wake = () => f(undefined)));
    }
  }
}

/** @implements {GuestProcess} */
class Job {
  stdout = new Output((n) => this.#shown(n));
  stderr = new Output();
  /** @type {GuestProcess["exited"]} */
  exited;
  /** Resolves when it runs. @type {Promise<void>} */
  started;
  message; // what to run
  #send; // to the guest, once it has asked
  #early = /** @type {Uint8Array[]} */ ([]); // what there was to say before that
  #input = /** @type {{ bytes: Uint8Array, taken: () => void }[]} */ ([]);
  #wanted = false; // the guest can take a piece
  #closed = false;
  #over = false;
  #terminal;
  #unsaid = 0; // bytes that a terminal has shown
  #runs;
  #done;
  #fail;

  /** @param {Uint8Array} message @param {boolean} terminal */
  constructor(message, terminal) {
    this.message = message;
    this.#terminal = terminal;
    this.started = new Promise((runs) => (this.#runs = runs));
    this.exited = new Promise((done, fail) => ((this.#done = done), (this.#fail = fail)));
    this.exited.catch(() => {}); // it is no news to somebody who does not wait for it
  }
  stdin = {
    /** @param {string | ArrayBuffer | ArrayBufferView} data */
    write: async (data) => {
      const bytes = bytesOf(data);
      const all = [];
      for (let at = 0; at < bytes.length && !this.#closed; at += PIECE)
        all.push(new Promise((taken) => this.#input.push({ bytes: bytes.subarray(at, at + PIECE), taken: () => taken(undefined) })));
      this.#feed();
      await Promise.all(all);
    },
    end: () => {
      if (!this.#closed) this.#input.push({ bytes: new Uint8Array(), taken: () => (this.#closed = true) });
      this.#feed();
    },
  };
  #feed() {
    if (!this.#wanted || !this.#input.length) return;
    this.#wanted = false;
    const { bytes, taken } = /** @type {any} */ (this.#input.shift());
    this.#say("0", bytes);
    taken();
  }
  #say(type, bytes = new Uint8Array()) {
    if (this.#over) return;
    const m = new Uint8Array(1 + bytes.length);
    m[0] = type.charCodeAt(0);
    m.set(bytes, 1);
    if (this.#send) this.#send(m);
    else this.#early.push(m);
  }
  /** @type {GuestProcess["kill"]} */
  kill = (signal = "SIGTERM") => {
    const n = typeof signal === "number" ? signal : SIGNALS[signal];
    if (!n) throw new TypeError(`no signal ${signal}`);
    this.#say("k", new Uint8Array([n]));
  };

  /** @param {number} n */
  #shown(n) {
    if (!this.#terminal || (this.#unsaid += n) < SHOWN) return;
    this.#say("s", encoder.encode(String(this.#unsaid)));
    this.#unsaid = 0;
  }
  /** @param {ConsoleSize} size */
  resize = (size) => this.#say("z", encoder.encode(sizeOf(size)));
  hangUp = () => this.#say("h");

  /** The guest has asked for this job. */
  start(send) {
    this.#send = send;
    send(this.message);
    for (const m of this.#early.splice(0)) send(m);
  }
  /** @param {Uint8Array} m */
  hear(m) {
    const rest = m.subarray(1);
    switch (String.fromCharCode(m[0])) {
      case "1": return this.stdout.push(rest);
      case "2": return this.stderr.push(rest);
      case "0": return (this.#wanted = true), this.#runs(), this.#feed();
      case "c": return this.#noInput();
      case "x":
        this.#say("x");
        return this.end(rest[0] ? { code: null, signal: NAMES[rest[1]] ?? `SIG${rest[1]}` } : { code: rest[1], signal: null });
      case "!":
        this.#say("x");
        return this.end(undefined, new Error(new TextDecoder().decode(rest)));
    }
  }
  #noInput() {
    this.#closed = true;
    for (const { taken } of this.#input.splice(0)) taken();
  }
  end(result, error) {
    this.#over = true;
    this.#noInput();
    this.stdout.end();
    this.stderr.end();
    if (result) this.#done(result);
    else this.#fail(error);
  }
}

/** The jobs of one machine. */
export class Jobs {
  #next = 0;
  #waiting = /** @type {number[]} */ ([]);
  #jobs = /** @type {Map<string, Job>} */ (new Map());
  #running = 0;
  #wake = () => {};
  #ready;
  #over; // why there will be no more
  /** Resolves when the guest is ready to run programs. */
  ready = new Promise((f) => (this.#ready = f));

  /** What the page offers for it, as /page/.exec. Only root gets in. */
  offer() {
    const jobs = this;
    return privately({
      jobs: async function* () {
        jobs.#ready();
        for (;;) {
          while (jobs.#waiting.length && jobs.#running < AT_ONCE) {
            jobs.#running++;
            yield `${jobs.#waiting.shift()}\n`;
          }
          await new Promise((f) => (jobs.#wake = () => f(undefined)));
        }
      },
      job: channel((send) => {
        let job;
        let id;
        return {
          message(m) {
            if (job) return job.hear(m);
            id = new TextDecoder().decode(m.subarray(1));
            job = jobs.#jobs.get(id);
            job?.start(send);
          },
          close() {
            if (!jobs.#jobs.delete(id)) return;
            jobs.#running--;
            jobs.#wake();
            // This does nothing if it has said how it ended.
            job.end(undefined, new Error("the program's end is not known: /bin/pageexec was killed"));
          },
        };
      }),
    });
  }

  /** @type {(command: string | string[], options?: SpawnOptions) => Job} */
  spawn(command, options) {
    if (!command.length) throw new TypeError("there is no program to run");
    return this.#start(command, options);
  }
  /** @type {(command: string | string[], options?: SpawnOptions, size?: ConsoleSize) => Job} */
  #start(command, { cwd = "", env = {}, user = "" } = {}, size) {
    if (this.#over) throw this.#over;
    const shell = typeof command === "string";
    const argv = shell ? [command] : command;
    const words = [size ? sizeOf(size) : "", user, cwd, shell ? "1" : "0", String(argv.length), ...argv, ...Object.entries(env).map(([k, v]) => `${k}=${v}`)];
    if (words.some((w) => w.includes("\0"))) throw new TypeError("an argument cannot have a zero byte in it");
    const message = encoder.encode(`R${words.map((w) => `${w}\0`).join("")}`);
    if (message.length > PIECE) throw new RangeError("the command and its environment are too long: put some of it into standard input or a file");
    const job = new Job(message, size !== undefined);
    this.#jobs.set(String(++this.#next), job);
    this.#waiting.push(this.#next);
    this.#wake();
    return job;
  }

  /** @type {(command: string | string[], options?: ExecOptions) => Promise<ExecResult>} */
  async exec(command, { input, timeout, signal, maxOutput = 16 << 20, ...options } = {}) {
    signal?.throwIfAborted();
    const job = this.spawn(command, options);
    if (input !== undefined) job.stdin.write(input);
    job.stdin.end();
    let timedOut = false;
    let truncated = false;
    const kill = () => job.kill("SIGKILL");
    signal?.addEventListener("abort", kill);
    const timer = timeout === undefined ? undefined : setTimeout(() => ((timedOut = true), kill()), timeout);
    const collect = async (stream) => {
      const decoder = new TextDecoder();
      let text = "";
      let left = maxOutput;
      for await (const part of stream) {
        if (part.length > left) truncated = true;
        text += decoder.decode(part.subarray(0, left), { stream: true });
        left = Math.max(0, left - part.length);
      }
      return text + decoder.decode();
    };
    try {
      const [stdout, stderr, how] = await Promise.all([collect(job.stdout), collect(job.stderr), job.exited]);
      signal?.throwIfAborted();
      return { ...how, stdout, stderr, timedOut, truncated };
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", kill);
    }
  }

  /** @type {(terminal: TerminalLike, options?: TerminalOptions) => Promise<GuestTerminal>} */
  async openTerminal(terminal, { command = [], ...options } = {}) {
    const job = this.#start(command, options, terminal.size ?? { cols: 80, rows: 24 });
    let closed = false;
    const type = job.stdin.write;
    terminal.onData?.((data) => void type(data));
    terminal.onResize?.(job.resize);
    const show = async () => {
      for await (const part of job.stdout) if (!closed) await terminal.write(part);
    };
    const shown = show();
    // Whoever waits for its end then has all that it wrote.
    const exited = job.exited.then((how) => shown.then(() => how));
    exited.catch(() => {});
    const close = () => ((closed = true), job.hangUp());
    shown.catch(close);
    await Promise.race([job.started, exited]);
    return { exited, type, resize: job.resize, kill: job.kill, close };
  }

  /** The machine has stopped. */
  end() {
    this.#over ??= new Error("the machine has stopped");
    for (const job of this.#jobs.values()) job.end(undefined, this.#over);
    this.#jobs.clear();
  }
}
