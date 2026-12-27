// The types of what docs/embedding.md describes. The rest of the declarations are made from
// the comments in the code, by `tsc`, which also checks the code against these.

/** What a machine boots from: see loadImages(). */
export interface Images {
  wasm: WebAssembly.Module;
  firmware: Uint8Array;
  kernel: Uint8Array;
  initrd: Uint8Array;
  /** Which code on the disks to compile first: docs/speed.md. */
  profile?: Uint8Array;
  disks: Disk[];
}

export interface LoadOptions {
  /** The hart. The file `jarvis_wasm.wasm` beside index.js, if left out. */
  wasm?: string | URL | WebAssembly.Module;
}

/** A read-only disk, for /usr. Disks are put on top of each other by name, the first on top. */
export interface Disk {
  name: string;
  /** In bytes. */
  size: number;
  read(offset: number, length: number): Promise<Uint8Array>;
  /** The same if that takes no download. Otherwise it fails. */
  cached?(offset: number, length: number): Promise<Uint8Array>;
}

/** A file system for the guest: docs/browser-files.md, docs/host-files.md. */
export interface Mount {
  /** Where the guest has it, with `:ro` after it if it is read-only, or `:own` if nobody else changes it. */
  tag: string;
  /** Answers a message of 9P2000.L. */
  request(message: Uint8Array): Promise<Uint8Array>;
}

export interface ConsoleSize {
  cols: number;
  rows: number;
}

/**
 * What boot() and Machine.openTerminal() need of a terminal: the one of term.js, or xterm.js's, or
 * one's own.
 */
export interface TerminalLike {
  /** openTerminal() waits for a promise, and then so does a program that has more to write. */
  write(data: Uint8Array): unknown;
  onData?(listener: (data: string | Uint8Array) => void): unknown;
  /** 80 by 24, if left out. */
  size?: ConsoleSize;
  onResize?(listener: (size: ConsoleSize) => void): unknown;
}

/** How a machine ended: the code after a power-off, an error, or neither after stop(). */
export interface Stopped {
  code?: number;
  error?: string;
  /** Instructions, and milliseconds, in all and of work. */
  steps?: number;
  ms?: number;
  busy?: number;
}

interface CommonOptions {
  /** Read-only disks, in place of those of the images. */
  disks?: Disk[];
  mounts?: Mount[];
  /** More arguments for the kernel, such as `quiet`. */
  args?: string;
  /** 256 if left out. */
  ramMiB?: number;
  /** Of the console. A terminal that has a size is asked for it. */
  size?: ConsoleSize;
  /** What to offer to programs from the start: see Machine.expose(). */
  page?: Record<string, Offered>;
  onConsole?(data: Uint8Array): void;
  onStop?(why: Stopped): void;
  /** A JavaScript process has started. */
  onSpawn?(): void;
  /** An error in a function of a file, of which the program sees only a number. */
  onPageError?(error: unknown, path: string): void;
  /**
   * `false` for a guest without JavaScript processes. They can do all that the page can, or under
   * Node all that you can on this computer, so say this if you do not trust what runs in the guest.
   */
  jsProcesses?: boolean;
  /** `false` not to compile programs before they run while the guest is idle: docs/speed.md. */
  ahead?: boolean;
}

export interface BootOptions extends CommonOptions {
  /**
   * The directory with the images, relative to the page, or under Node a path. Or what
   * loadImages() returned, to boot several machines from. `"images"` if left out.
   */
  images?: string | URL | Images;
  /** As for loadImages(). */
  wasm?: LoadOptions["wasm"];
  /** The console. Without one, there is only onConsole(). */
  terminal?: TerminalLike;
}

export interface MachineOptions extends CommonOptions {
  wasm: WebAssembly.Module;
  images: Pick<Images, "firmware" | "kernel" | "initrd" | "profile">;
}

// --- programs, run from outside --------------------------------------------------

export interface SpawnOptions {
  /** The directory to run in. The user's home if left out. */
  cwd?: string;
  /** More of the environment. */
  env?: Record<string, string>;
  /** Who runs it: `user` if left out, who becomes root with doas, or `root`. */
  user?: string;
}

export interface ExecOptions extends SpawnOptions {
  /** Its standard input. */
  input?: string | ArrayBuffer | ArrayBufferView;
  /** Kill it, and all that it has started, after so many milliseconds. */
  timeout?: number;
  /** Kill it when this fires. exec() then fails with its reason. */
  signal?: AbortSignal;
  /** How many bytes to keep of each stream. 16 MiB if left out. */
  maxOutput?: number;
}

/** One of the two is not null. */
export type Ended = { code: number; signal: null } | { code: null; signal: string };

export type ExecResult = Ended & {
  stdout: string;
  stderr: string;
  /** Whether it was killed for `timeout`. */
  timedOut: boolean;
  /** Whether it wrote more than `maxOutput`. */
  truncated: boolean;
};

export interface GuestProcess {
  stdin: {
    /** Resolves when the guest has taken all of it, or the program takes no more. */
    write(data: string | ArrayBuffer | ArrayBufferView): Promise<void>;
    end(): void;
  };
  stdout: AsyncIterable<Uint8Array>;
  stderr: AsyncIterable<Uint8Array>;
  /** Resolves when it has ended. Fails if it could not start, or the machine stopped. */
  exited: Promise<Ended>;
  /** Sends a signal, by name or number, to it and all that it has started. SIGTERM if left out. */
  kill(signal?: string | number): void;
}

export interface TerminalOptions extends SpawnOptions {
  /** As for exec(): text for the shell, or a program and its arguments. A login shell if left out. */
  command?: string | string[];
}

/** A program in a terminal of its own: see Machine.openTerminal(). */
export interface GuestTerminal {
  /** Resolves when the program has ended and the terminal has got all that it wrote. */
  exited: Promise<Ended>;
  /** Types something, and resolves when the guest has taken it. */
  type(data: string | ArrayBuffer | ArrayBufferView): Promise<void>;
  /** For a terminal without onResize(). */
  resize(size: ConsoleSize): void;
  /** Sends the program a signal, SIGTERM if nothing else is said. ^C is `type("\x03")`. */
  kill(signal?: string | number): void;
  /**
   * Hangs up, as closing a terminal's window does. The program gets SIGHUP, which ends a shell and
   * what runs in it, and nothing is written to the terminal any more.
   */
  close(): void;
}

// --- what a page offers to programs ----------------------------------------------

/**
 * Something for Machine.expose(): a function is a command, an object a directory of more, and the
 * rest is what file(), value(), feed(), events(), command() and object() make.
 */
export type Offered = Offer | ((...args: any[]) => unknown) | { [name: string]: Offered };
export interface Offer {
  readonly kind: number;
  readonly mode: number;
}
/** What feed() makes. */
export interface Feed extends Offer {
  /** Gives everybody who reads the file a line: text, or anything else as JSON. */
  push(item: unknown): void;
}

/** What the functions of files and commands get to know. */
export interface Context {
  /** Fires when the process closes the file, ends or is killed. */
  signal: AbortSignal;
  pid: number;
}
export type Awaitable<T> = T | PromiseLike<T>;

/** What file() takes. */
export interface FileOptions {
  /** What a reader sees: text, bytes, a Blob, anything else as JSON, or an iterable or stream of them. */
  get?(context: Context): unknown;
  /** Gets everything that was written, once, when the file is closed. */
  set?(text: string, context: Context & { bytes: Uint8Array }): unknown;
  /** Gets it as it comes instead. */
  write?(bytes: Uint8Array, context: Context): unknown;
}
/** What value() takes. */
export interface ValueOptions {
  get?(context: Context): unknown;
  set?(text: string, context: Context): unknown;
}

export interface CommandContext extends Context {
  /** The command first. */
  argv: string[];
  cwd: string;
  env: Record<string, string>;
  stdin: AsyncIterable<Uint8Array> & {
    text(): Promise<string>;
    bytes(): Promise<Uint8Array>;
    lines(): AsyncIterable<string>;
  };
  stdout: CommandOutput;
  stderr: CommandOutput;
}
export interface CommandOutput {
  /** Resolves when the process has taken it. */
  write(data: unknown): Promise<void>;
}
export interface ObjectContext extends Context {
  /** Marks what has to move and not be copied, and returns it. */
  transfer<T extends Transferable>(x: T): T;
}
