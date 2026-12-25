// The page's terminal: Ghostty's own, compiled to wasm (libghostty-vt), with
// ghostty-web to draw it and to read the keyboard, in Iosevka Term. This module
// knows nothing of the machine. scripts/build-terminal.sh makes the files that it
// loads.

const FONT = '"Iosevka Term"';
const BACKGROUND = "#1e1e1e"; // ghostty-web's own
/** Where scripts/build-terminal.sh's output is served. */
const ASSETS = new URL("./terminal/", import.meta.url);

/** The library, Ghostty itself and the font's CSS, loaded once for all terminals. */
let loading;
const load = (assets) =>
  (loading ??= Promise.all([
    import(new URL("ghostty-web.js", assets)),
    stylesheet(new URL("iosevka-term.css", assets)),
  ]).then(async ([lib]) => {
    const [ghostty] = await Promise.all([
      lib.Ghostty.load(new URL("ghostty-vt.wasm", assets).href),
      // Only the piece with the letters, to measure. Others come as they are shown.
      document.fonts.load(`16px ${FONT}`).catch(() => {}),
    ]);
    return { ...lib, ghostty };
  }));

function stylesheet(url) {
  return new Promise((done) => {
    const link = Object.assign(document.createElement("link"), { rel: "stylesheet", href: url });
    // Without it, the terminal still works, in the browser's monospace font.
    link.onload = link.onerror = done;
    document.head.append(link);
  });
}

export class Terminal {
  #term;
  #fit;
  #text;
  /** All text ever written, if create() was asked to keep it. */
  log;

  /**
   * Puts a terminal in an element, as large as fits, and keeps it so. The element
   * has to have a size of its own.
   * @param {HTMLElement} element
   * @param {object} [o]
   * @param {number} [o.fontSize] in CSS pixels
   * @param {string} [o.fontFamily] in place of Iosevka
   * @param {object} [o.theme] colors, by their names in xterm.js
   * @param {number} [o.scrollback] in lines
   * @param {boolean} [o.log] keep all output, for tests
   * @param {URL} [o.assets]
   */
  static async create(element, o = {}) {
    const { Terminal: Ghost, FitAddon, ghostty } = await load(o.assets ?? ASSETS);
    const t = new Terminal();
    if (o.log) (t.log = ""), (t.#text = new TextDecoder());
    const term = (t.#term = new Ghost({
      ghostty,
      fontFamily: o.fontFamily ?? `${FONT}, monospace`,
      fontSize: o.fontSize ?? 16,
      scrollback: o.scrollback ?? 10_000,
      theme: { background: BACKGROUND, ...o.theme },
      autoFocus: false,
    }));
    // Its own element, since ghostty-web makes one that is typed into of it.
    const inner = document.createElement("div");
    inner.style.height = "100%";
    element.style.background = o.theme?.background ?? BACKGROUND;
    element.replaceChildren(inner);
    term.open(inner);
    // Whatever style the page has for its own canvases would shrink this one.
    Object.assign(inner.querySelector("canvas").style, { border: "0", padding: "0", maxWidth: "none" });
    t.#fit = new FitAddon();
    term.loadAddon(t.#fit);
    t.#fit.fit();
    t.#fit.observeResize();
    return t;
  }

  /**
   * What is typed or pasted goes to `f`, and so do Ghostty's answers to programs
   * that ask it something.
   * @param {(data: Uint8Array) => void} f
   */
  onData(f) {
    const text = new TextEncoder();
    this.#term.onData((s) => f(text.encode(s)));
    this.#term.onBinary((s) => f(Uint8Array.from(s, (c) => c.charCodeAt(0))));
  }
  /** @returns {{cols: number, rows: number}} */
  get size() {
    return { cols: this.#term.cols, rows: this.#term.rows };
  }
  /** Tells `f` the size when it changes. */
  onResize(f) {
    this.#term.onResize(() => f(this.size));
  }
  /** Shows output. @param {Uint8Array | string} data */
  write(data) {
    if (this.#text) this.log += typeof data === "string" ? data : this.#text.decode(data, { stream: true });
    this.#term.write(data);
  }
  focus() {
    this.#term.focus();
  }
  dispose() {
    this.#fit.dispose();
    this.#term.dispose();
  }
  /** The ghostty-web terminal, whose API is mostly xterm.js's. */
  get ghostty() {
    return this.#term;
  }
}
