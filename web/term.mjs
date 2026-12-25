// A small VT100: enough for a shell with line editing, vi, top and less.
// It draws into a <pre>, and turns key presses into bytes.

const COLORS = ["#444", "#c33", "#2a2", "#a80", "#36c", "#a3a", "#088", "#aaa"];

export class Terminal {
  #el;
  #send = () => {};
  #rows;
  #cols;
  #lines = []; // scrolled off
  #screen;
  #row = 0;
  #col = 0;
  #top = 0;
  #bottom;
  #wrap = false; // the cursor is past the last column
  #style = "";
  #pen = { bold: false, inverse: false, color: undefined };
  #saved = [0, 0];
  #esc = "";
  #decoder = new TextDecoder();
  #dirty = false;
  /** All text ever written, for tests. */
  log = "";

  constructor(el, { rows = 24, cols = 80 } = {}) {
    [this.#el, this.#rows, this.#cols] = [el, rows, cols];
    this.#bottom = rows - 1;
    this.#screen = Array.from({ length: rows }, () => this.#blank());
    el.tabIndex = 0;
    el.style.width = `${cols}ch`;
    el.addEventListener("keydown", (e) => this.#key(e));
    el.addEventListener("paste", (e) => {
      this.#send(new TextEncoder().encode(e.clipboardData.getData("text").replace(/\r?\n/g, "\r")));
      e.preventDefault();
    });
  }

  /** What is typed goes to `f`, as bytes. */
  onData(f) {
    this.#send = f;
  }

  #blank() {
    return Array.from({ length: this.#cols }, () => [" ", ""]);
  }

  write(bytes) {
    const text = this.#decoder.decode(bytes, { stream: true });
    this.log += text;
    for (const c of text) this.#char(c);
    if (this.#dirty) return;
    this.#dirty = true;
    requestAnimationFrame(() => this.#draw());
  }

  #char(c) {
    if (this.#esc) {
      this.#esc += c;
      if (/^\x1b(\[[0-?]*[ -/]*[@-~]|[()].|[^[()])$/.test(this.#esc)) {
        this.#escape(this.#esc.slice(1));
        this.#esc = "";
      }
    } else if (c === "\x1b") this.#esc = c;
    else if (c === "\r") (this.#col = 0), (this.#wrap = false);
    else if (c === "\n") this.#down();
    else if (c === "\b") (this.#col = Math.max(this.#col - 1, 0)), (this.#wrap = false);
    else if (c === "\t") this.#col = Math.min((this.#col | 7) + 1, this.#cols - 1);
    else if (c >= " ") {
      if (this.#wrap) (this.#col = 0), (this.#wrap = false), this.#down();
      this.#screen[this.#row][this.#col] = [c, this.#style];
      if (this.#col === this.#cols - 1) this.#wrap = true;
      else this.#col++;
    }
  }
  #down() {
    if (this.#row === this.#bottom) this.#scroll(1);
    else if (this.#row < this.#rows - 1) this.#row++;
  }
  #scroll(n) {
    for (; n > 0; n--) {
      const [gone] = this.#screen.splice(this.#top, 1);
      this.#screen.splice(this.#bottom, 0, this.#blank());
      if (this.#top === 0) this.#lines.push(gone);
    }
    for (; n < 0; n++) {
      this.#screen.splice(this.#bottom, 1);
      this.#screen.splice(this.#top, 0, this.#blank());
    }
    this.#lines.splice(0, this.#lines.length - 2000);
  }
  #at(row, col) {
    this.#row = Math.min(Math.max(row, 0), this.#rows - 1);
    this.#col = Math.min(Math.max(col, 0), this.#cols - 1);
    this.#wrap = false;
  }
  #erase(row, from, to) {
    for (let i = from; i < to; i++) this.#screen[row][i] = [" ", ""];
  }

  #escape(s) {
    const [r, c] = [this.#row, this.#col];
    if (s === "7") return void (this.#saved = [r, c]);
    if (s === "8") return this.#at(...this.#saved);
    if (s === "M") return r === this.#top ? this.#scroll(-1) : this.#at(r - 1, c);
    if (s[0] !== "[") return;
    const kind = s.at(-1);
    const p = s.slice(1, -1).split(";").map(Number);
    const n = p[0] || 1;
    const line = this.#screen[r];
    if (kind === "A") this.#at(r - n, c);
    else if (kind === "B") this.#at(r + n, c);
    else if (kind === "C") this.#at(r, c + n);
    else if (kind === "D") this.#at(r, c - n);
    else if (kind === "G") this.#at(r, n - 1);
    else if (kind === "d") this.#at(n - 1, c);
    else if (kind === "H" || kind === "f") this.#at(n - 1, (p[1] || 1) - 1);
    else if (kind === "K") this.#erase(r, p[0] ? 0 : c, p[0] === 1 ? c + 1 : this.#cols);
    else if (kind === "J") {
      this.#erase(r, p[0] ? 0 : c, p[0] === 1 ? c + 1 : this.#cols);
      for (let i = 0; i < this.#rows; i++)
        if (p[0] === 2 || p[0] === 3 || (p[0] === 1 ? i < r : i > r)) this.#erase(i, 0, this.#cols);
    } else if (kind === "P") line.splice(c, n), line.push(...this.#blank().slice(0, this.#cols - line.length));
    else if (kind === "@") line.splice(c, 0, ...this.#blank().slice(0, n)), (line.length = this.#cols);
    else if (kind === "L" || kind === "M") {
      const top = this.#top;
      this.#top = r;
      this.#scroll(kind === "M" ? n : -n);
      this.#top = top;
    } else if (kind === "r") {
      [this.#top, this.#bottom] = [n - 1, (p[1] || this.#rows) - 1];
      this.#at(0, 0);
    } else if (kind === "n" && p[0] === 6) this.#send(new TextEncoder().encode(`\x1b[${r + 1};${c + 1}R`));
    else if (kind === "m") this.#pens(p);
  }
  #pens(list) {
    const pen = this.#pen;
    for (const v of list) {
      if (v === 0) Object.assign(pen, { bold: false, inverse: false, color: undefined });
      else if (v === 1) pen.bold = true;
      else if (v === 7) pen.inverse = true;
      else if (v === 22) pen.bold = false;
      else if (v === 27) pen.inverse = false;
      else if (v >= 30 && v < 38) pen.color = COLORS[v - 30];
      else if (v >= 90 && v < 98) pen.color = COLORS[v - 90];
      else if (v === 39) pen.color = undefined;
    }
    this.#style =
      (pen.bold ? "font-weight:bold;" : "") +
      (pen.color ? `color:${pen.color};` : "") +
      (pen.inverse ? "filter:invert(1);background:Canvas;" : "");
  }

  #draw() {
    this.#dirty = false;
    const el = this.#el;
    const follow = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    const out = document.createDocumentFragment();
    let [run, style] = ["", ""];
    const flush = (next) => {
      if (run && style) {
        const s = document.createElement("span");
        s.style.cssText = style;
        s.textContent = run;
        out.append(s);
      } else if (run) out.append(run);
      [run, style] = ["", next];
    };
    const line = (cells, cursor) => {
      cells.forEach(([c, s], i) => {
        const now = i === cursor ? `${s}outline:1px solid;` : s;
        if (now !== style) flush(now);
        run += c;
      });
      if (style) flush("");
      run += "\n";
    };
    for (const l of this.#lines) line(l);
    this.#screen.forEach((l, i) => line(l, i === this.#row ? this.#col : undefined));
    flush("");
    el.replaceChildren(out);
    if (follow) el.scrollTop = el.scrollHeight;
  }

  #key(e) {
    if (e.ctrlKey && e.key === "c" && !getSelection().isCollapsed) return; // copy
    if (e.metaKey || (e.ctrlKey && e.shiftKey) || (e.ctrlKey && e.key === "v")) return;
    const named = {
      Enter: "\r", Backspace: "\x7f", Tab: "\t", Escape: "\x1b", Delete: "\x1b[3~",
      ArrowUp: "\x1b[A", ArrowDown: "\x1b[B", ArrowRight: "\x1b[C", ArrowLeft: "\x1b[D",
      Home: "\x1b[H", End: "\x1b[F", PageUp: "\x1b[5~", PageDown: "\x1b[6~",
    };
    let s = named[e.key] ?? (e.key.length === 1 ? e.key : undefined);
    if (s === undefined) return;
    if (e.ctrlKey && s.length === 1 && /[a-z@[\\\]^_ ]/i.test(s)) s = String.fromCharCode(s.toUpperCase().charCodeAt(0) & 31);
    if (e.altKey) s = `\x1b${s}`;
    this.#send(new TextEncoder().encode(s));
    e.preventDefault();
  }
}
