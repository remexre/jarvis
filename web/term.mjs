// The page's terminal: Ghostty's own, compiled to wasm (libghostty-vt), with
// ghostty-web to draw it and to read the keyboard, in Iosevka Term. This module
// knows nothing of the machine. scripts/build-terminal.sh makes the files that it
// loads.

const FONT = '"Iosevka Term"';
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

  /**
   * Puts a terminal in an element, as large as fits, and keeps it so. The element
   * has to have a size of its own.
   * @param {HTMLElement} element
   * @param {object} [o]
   * @param {(data: Uint8Array) => void} [o.onInput] what was typed or pasted, and
   *   Ghostty's answers to programs that ask it something
   * @param {(size: {cols: number, rows: number}) => void} [o.onResize]
   * @param {number} [o.fontSize] in CSS pixels
   * @param {string} [o.fontFamily] in place of Iosevka
   * @param {object} [o.theme] colors, by their names in xterm.js
   * @param {number} [o.scrollback] in lines
   * @param {URL} [o.assets]
   */
  static async create(element, o = {}) {
    const { assets = ASSETS, onInput = () => {}, onResize = () => {} } = o;
    const { Terminal: Ghost, FitAddon, ghostty } = await load(assets);
    const t = new Terminal();
    const term = (t.#term = new Ghost({
      ghostty,
      fontFamily: o.fontFamily ?? `${FONT}, monospace`,
      fontSize: o.fontSize ?? 16,
      scrollback: o.scrollback ?? 10_000,
      theme: o.theme,
      autoFocus: false,
    }));
    term.open(element);
    t.#fit = new FitAddon();
    term.loadAddon(t.#fit);
    t.#fit.fit();
    t.#fit.observeResize();
    const text = new TextEncoder();
    term.onData((s) => onInput(text.encode(s)));
    term.onBinary((s) => onInput(Uint8Array.from(s, (c) => c.charCodeAt(0))));
    term.onResize(({ cols, rows }) => onResize({ cols, rows }));
    return t;
  }

  get size() {
    return { cols: this.#term.cols, rows: this.#term.rows };
  }
  /** Shows output. @param {Uint8Array | string} data */
  write(data) {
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
