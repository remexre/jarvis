// Wraps the exports of crates/wasm. Works in browsers, workers and Node.

export class Jarvis {
  #x;
  #h;

  /** @param {BufferSource | WebAssembly.Module} wasm */
  static async create(wasm, { ramMiB = 64 } = {}) {
    const r = await WebAssembly.instantiate(wasm, {});
    const j = new Jarvis();
    j.#x = (r.instance ?? r).exports;
    j.#h = j.#x.jarvis_create(ramMiB);
    return j;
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
  /** Sets mtime, in ticks, from a Number or BigInt. */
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
    const chunks = [];
    const p = this.#x.jarvis_alloc(4096);
    for (let n; (n = this.#x.jarvis_console_read(this.#h, p, 4096)) > 0; )
      chunks.push(...this.#bytes(p, n));
    this.#x.jarvis_free(p, 4096);
    return Uint8Array.from(chunks);
  }
  writeConsole(data) {
    this.#with(data, (p, n) => this.#x.jarvis_console_write(this.#h, p, n));
  }
  /** A view of guest RAM. Do not hold it across other calls. */
  get ram() {
    return this.#bytes(this.#x.jarvis_ram(this.#h), this.#x.jarvis_ram_size(this.#h));
  }
  destroy() {
    this.#x.jarvis_destroy(this.#h);
  }
}
