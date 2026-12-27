// The page's terminal: Ghostty's own, compiled to wasm (libghostty-vt), with
// ghostty-web to draw it and to read the keyboard, in Iosevka Term. This module
// knows nothing of the machine. scripts/build-terminal.sh makes the files that it
// loads.
import { unpack } from "./unpack.js";

const FONT = '"Iosevka Term"';
/**
 * The xterm-blueshift theme: xterm's colors but for the two blues, white on black.
 * The other 240 colors are Ghostty's defaults, which are xterm's too. As in
 * Ghostty, bold does not change a color.
 */
export const THEME = {
  background: "#000000", foreground: "#ffffff",
  cursor: "#ffffff",
  selectionBackground: "#ffffff", selectionForeground: "#000000",
  black: "#000000", brightBlack: "#7f7f7f",
  red: "#cd0000", brightRed: "#ff0000",
  green: "#00cd00", brightGreen: "#00ff00",
  yellow: "#cdcd00", brightYellow: "#ffff00",
  blue: "#0000ff", brightBlue: "#007fff",
  magenta: "#cd00cd", brightMagenta: "#ff00ff",
  cyan: "#00cdcd", brightCyan: "#00ffff",
  white: "#e5e5e5", brightWhite: "#ffffff",
};
/** Where scripts/build-terminal.sh's output is served. */
const ASSETS = new URL(/* @vite-ignore */ "./terminal/", import.meta.url);

/** The library, Ghostty itself and the font's CSS, loaded once for all terminals. */
let loading;
const load = (assets) =>
  (loading ??= Promise.all([
    import(/* @vite-ignore */ new URL("ghostty-web.js", assets).href),
    wasm(new URL("ghostty-vt.wasm", assets)),
    stylesheet(new URL("iosevka-term.css", assets)),
  ]).then(async ([lib, vt]) => {
    const [ghostty] = await Promise.all([
      lib.Ghostty.load(vt).finally(() => URL.revokeObjectURL(vt)),
      // Only the piece with the letters, to measure. Others come as they are shown.
      document.fonts.load(`16px ${FONT}`).catch(() => {}),
    ]);
    return { ...lib, ghostty };
  }));

/** Fetches Ghostty, which may be packed, and returns a URL of what is in it, all that load() takes. */
async function wasm(url) {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
  return URL.createObjectURL(new Blob([await unpack(new Uint8Array(await r.arrayBuffer()))], { type: "application/wasm" }));
}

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
  log = /** @type {string | undefined} */ (undefined);

  /**
   * Puts a terminal in an element, as large as fits, and keeps it so. The element
   * has to have a size of its own.
   * @param {HTMLElement} element
   * @param {object} [o]
   * @param {number} [o.fontSize] in CSS pixels
   * @param {string} [o.fontFamily] in place of Iosevka
   * @param {object} [o.theme] colors in place of THEME's, by their names in xterm.js
   * @param {number} [o.scrollback] in lines
   * @param {boolean} [o.log] keep all output, for tests
   * @param {URL} [o.assets]
   */
  static async create(element, o = {}) {
    const { Terminal: Ghost, FitAddon, ghostty } = await load(o.assets ?? ASSETS);
    const t = new Terminal();
    if (o.log) (t.log = ""), (t.#text = new TextDecoder());
    const theme = { ...THEME, ...o.theme };
    const term = (t.#term = new Ghost({
      ghostty,
      fontFamily: o.fontFamily ?? `${FONT}, monospace`,
      fontSize: o.fontSize ?? 16,
      scrollback: o.scrollback ?? 10_000,
      theme,
      autoFocus: false,
    }));
    // Its own element, since ghostty-web makes one that is typed into of it.
    const inner = document.createElement("div");
    inner.style.height = "100%";
    element.style.background = theme.background;
    element.replaceChildren(inner);
    term.open(inner);
    // Whatever style the page has for its own canvases would shrink this one.
    Object.assign(/** @type {HTMLCanvasElement} */ (inner.querySelector("canvas")).style, { border: "0", padding: "0", maxWidth: "none" });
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
  /** Tells `f` the size when it changes. @param {(size: { cols: number, rows: number }) => void} f */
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
