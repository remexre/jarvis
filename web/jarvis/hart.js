// Wraps the exports of crates/wasm. Works in browsers, workers and Node.

/**
 * What crates/wasm/src/jit.rs imports, to run code that it compiles while the guest runs.
 * `exports` gives that module's exports. All of it is synchronous: this has to be in a
 * worker, or in Node.
 */
export function jitImports(exports) {
  let e;
  return {
    start: (entries, list, count) => {
      const { memory: m, __indirect_function_table: t } = exports();
      e = { m, t };
      new Uint32Array(m.buffer, list >>> 0, count).forEach((f, i) => (e[String.fromCharCode(65 + i)] = t.get(f)));
      try {
        // A policy against compiling here shows with any module.
        new WebAssembly.Module(new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0]));
        return t.grow(entries);
      } catch {
        return -1;
      }
    },
    load: (at, length) => {
      try {
        const module = new WebAssembly.Module(new Uint8Array(e.m.buffer, at >>> 0, length));
        // This puts its functions into the table.
        new WebAssembly.Instance(module, { e });
        return true;
      } catch (error) {
        console.warn("jarvis: no more compiled code:", error);
        return false;
      }
    },
  };
}

export class Jarvis {
  /**
   * After how many steps code gets compiled, for new machines, and how many functions of it
   * there can be. 0 is never. In Node, the variable JIT sets the first.
   */
  static jit = { after: Number(globalThis.process?.env?.JIT ?? 50_000), funcs: 32_000 };

  #x;
  #h;

  /** @param {BufferSource | WebAssembly.Module} wasm */
  static async create(wasm, { ramMiB = 64 } = {}) {
    const j = new Jarvis();
    const r = await WebAssembly.instantiate(wasm, { jit: jitImports(() => j.#x) });
    j.#x = (r.instance ?? r).exports;
    j.#h = j.#x.jarvis_create(ramMiB);
    j.#startJit();
    return j;
  }

  /**
   * A machine about to boot Linux. All but `args` are bytes; `initrd` may be
   * left out. `js` adds a JavaScript port, for web/jarvis/machine.js to serve, and
   * `disks`, a list of { name, size }, disks whose requests nextDiskRequest() returns.
   * `mounts` is a list of tags, for file systems and nextMessage(), and `console` =
   * { cols, rows } a virtio console of that size, hvc0 to Linux. `seed`, 32 bytes, is
   * where the guest's random numbers start. `profile` says which code to compile sooner
   * than that turns out to be worth it (docs/speed.md).
   * @param {BufferSource | WebAssembly.Module} wasm
   */
  static async createLinux(wasm, {
    firmware, kernel, initrd = new Uint8Array(), args = "", ramMiB = 256, js = false,
    seed = crypto.getRandomValues(new Uint8Array(32)), disks = [], mounts = [], console = { cols: 0, rows: 0 },
    profile,
  }) {
    const j = await Jarvis.create(wasm, { ramMiB: 1 });
    const x = j.#x;
    x.jarvis_destroy(j.#h);
    const parts = [firmware, kernel, initrd, new TextEncoder().encode(args), seed];
    const list = new TextEncoder().encode(disks.map((d) => `${Math.floor(d.size / 512)} ${d.name}\n`).join(""));
    parts.push(list);
    parts.push(new TextEncoder().encode(mounts.join("\n")));
    const refs = parts.map((p) => {
      const at = x.jarvis_alloc(p.length);
      j.#bytes(at, p.length).set(p);
      return [at, p.length];
    });
    j.#h = x.jarvis_create_linux(
      ramMiB, ...refs.slice(0, 4).flat(), js, refs[4][0], ...refs.slice(5).flat(), console.cols, console.rows);
    for (const r of refs) x.jarvis_free(...r);
    if (j.#h === 0) throw new Error("the kernel is not a RISC-V Image, or RAM is too small");
    j.#startJit(profile);
    const key = crypto.getRandomValues(new Uint8Array(x.jarvis_ahead_key()));
    j.#with(key, (k) => j.#with(list, (p, n) => x.jarvis_ahead(j.#h, k, p, n)));
    return j;
  }

  #startJit(profile = new Uint8Array()) {
    const { after, funcs } = Jarvis.jit;
    this.#with(profile, (p, n) => this.#x.jarvis_jit(this.#h, after, funcs, p, n));
  }

  // Linear memory moves when it grows, so views are made fresh each time.
  #bytes(ptr, len) {
    return new Uint8Array(this.#x.memory.buffer, ptr >>> 0, len);
  }
  #with(data, f) {
    const p = this.#x.jarvis_alloc(data.length);
    try {
      this.#bytes(p, data.length).set(data);
      return f(p, data.length);
    } finally {
      this.#x.jarvis_free(p, data.length);
    }
  }

  loadElf(image) {
    if (this.#with(image, (p, n) => this.#x.jarvis_load_elf(this.#h, p, n)) !== 0)
      throw new Error("not an ELF32 image that fits in RAM");
  }
  /** Runs up to `steps` instructions and returns how many ran. */
  run(steps) {
    return this.#x.jarvis_run(this.#h, steps) >>> 0;
  }
  /** The same, clocked by steps, so that every host runs it identically. */
  runCounted(steps) {
    return this.#x.jarvis_run_counted(this.#h, steps) >>> 0;
  }
  /**
   * Programs on the disks can be compiled before they run: some of what the profile has,
   * while there is nothing else to do. This is what to read for that next, as { disk,
   * offset, length }, if anything. readAhead() takes the bytes, or none to do without them.
   */
  nextAhead() {
    return this.#with(new Uint8Array(12), (p) => {
      if (!this.#x.jarvis_ahead_next(this.#h, p)) return undefined;
      const [disk, first, count] = new Uint32Array(this.#x.memory.buffer, p >>> 0, 3);
      return { disk, offset: first * 4096, length: count * 4096 };
    });
  }
  readAhead(bytes = new Uint8Array()) {
    this.#with(bytes, (p, n) => this.#x.jarvis_ahead_read(this.#h, p, n));
  }
  /** Compiles up to `most` functions of what has been read. Returns whether there are more. */
  compileAhead(most) {
    return !!this.#x.jarvis_ahead_compile(this.#h, most);
  }
  /** How many functions have been compiled that way. */
  get functionsAhead() {
    return this.#x.jarvis_ahead_count(this.#h) >>> 0;
  }
  /** Ticks of 100 ns until the next timer interrupt, for when the hart is idle. */
  get idleTicks() {
    return this.#x.jarvis_idle_ticks(this.#h) >>> 0;
  }
  /** A 64-bit hash of guest RAM. */
  get ramHash() {
    const half = (i) => BigInt(this.#x.jarvis_ram_hash(this.#h, i) >>> 0);
    return (half(1) << 32n) | half(0);
  }
  /** Sets mtime, in ticks of 100 ns, from a Number or BigInt. */
  setTime(t) {
    const v = BigInt(t);
    this.#x.jarvis_set_time(this.#h, Number(v & 0xffffffffn), Number(v >> 32n));
  }
  /** Undefined while the program is still running. */
  get exitCode() {
    const c = this.#x.jarvis_exit_code(this.#h);
    return c < 0 ? undefined : c;
  }
  readConsole() {
    const SIZE = 1 << 14;
    let out = new Uint8Array();
    const p = this.#x.jarvis_alloc(SIZE);
    for (let n; (n = this.#x.jarvis_console_read(this.#h, p, SIZE)) > 0; ) {
      const all = new Uint8Array(out.length + n);
      all.set(out);
      all.set(this.#bytes(p, n), out.length);
      out = all;
    }
    this.#x.jarvis_free(p, SIZE);
    return out;
  }
  writeConsole(data) {
    this.#with(data, (p, n) => this.#x.jarvis_console_write(this.#h, p, n));
  }
  /** Tells the guest the new size of a virtio console. */
  resizeConsole(cols, rows) {
    this.#x.jarvis_console_resize(this.#h, cols, rows);
  }
  /**
   * The next event of the JavaScript port: its channel, and `what`: 0 for a
   * close, 1 for an open, and 1 + code for a ring.
   */
  nextJsEvent() {
    const e = this.#x.jarvis_js_event(this.#h);
    return e < 0 ? undefined : { ch: e & 0xff, what: e >> 8 };
  }
  /** A view of an open channel's window. Do not hold it across other calls. */
  jsWindow(ch) {
    const at = this.#x.jarvis_js_window(this.#h, ch);
    return at === 0 ? undefined : this.#bytes(at, this.#x.jarvis_js_window_size());
  }
  /** Interrupts the guest, after a write of `len` bytes at `off` in the window. */
  raiseJs(ch, off, len) {
    this.#x.jarvis_js_raise(this.#h, ch, off, len);
  }
  /** What the guest wants from a disk next: { disk, id, offset, length }, the last two in bytes. */
  nextDiskRequest() {
    const p = this.#x.jarvis_alloc(16);
    const id = this.#x.jarvis_disk_request(this.#h, p) >>> 0;
    const [disk, low, high, length] = new Uint32Array(this.#bytes(p, 16).slice().buffer);
    this.#x.jarvis_free(p, 16);
    return id === 0 ? undefined : { disk, id, offset: low + high * 2 ** 32, length };
  }
  /** Answers a request. Fewer bytes than it asked for are an I/O error. */
  completeDisk({ disk, id }, data) {
    this.#with(data, (p, n) => this.#x.jarvis_disk_complete(this.#h, disk, id, p, n));
  }
  /** The guest's next 9P message to a file system: { mount, id, message }. */
  nextMessage() {
    const p = this.#x.jarvis_alloc(12);
    const id = this.#x.jarvis_p9_request(this.#h, p) >>> 0;
    const [mount, at, length] = new Uint32Array(this.#bytes(p, 12).slice().buffer);
    this.#x.jarvis_free(p, 12);
    return id === 0 ? undefined : { mount, id, message: this.#bytes(at, length).slice() };
  }
  /** Answers one with a message. */
  completeMessage({ mount, id }, answer) {
    this.#with(answer, (p, n) => this.#x.jarvis_p9_complete(this.#h, mount, id, p, n));
  }
  /** A view of guest RAM. Do not hold it across other calls. */
  get ram() {
    return this.#bytes(this.#x.jarvis_ram(this.#h), this.#x.jarvis_ram_size(this.#h));
  }
  destroy() {
    this.#x.jarvis_destroy(this.#h);
  }
}
