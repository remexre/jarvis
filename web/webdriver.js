// Serves the page and opens it in a real browser, for tests, by WebDriver. Needs
// geckodriver on PATH, and Firefox where it looks for it, or in $FIREFOX. Or, if
// $CHROMIUM says where one is, chromedriver on PATH. $CHROMIUM_FLAGS are more for it.
// With $SITE, a directory from scripts/build-static.mjs, the page comes from there and
// a server that knows nothing of it, web/static-server.js.
import { spawn } from "node:child_process";
import { writeFile } from "node:fs/promises";

/** What WebDriver calls the keys that are not characters. */
export const KEY = {
  Backspace: "\uE003", Tab: "\uE004", Enter: "\uE007", Shift: "\uE008", Control: "\uE009", Alt: "\uE00A",
  Escape: "\uE00C", PageUp: "\uE00E", Home: "\uE011", Left: "\uE012", Up: "\uE013",
};

const kids = [];
/** Starts a program, which endAll() stops, and waits for a line of its output that matches. */
export function start(cmd, args, want) {
  const p = spawn(cmd, args, { stdio: ["ignore", "pipe", "inherit"] });
  kids.push(p);
  return new Promise((done, fail) => {
    let out = "";
    p.on("error", fail);
    p.on("exit", (c) => fail(new Error(`${cmd} ended with ${c}`)));
    p.stdout.on("data", (d) => {
      out += d;
      const m = want.exec(out);
      if (m) done(m);
    });
  });
}

export class Browser {
  #port = 20000 + (process.pid % 20000);
  #session;
  #url;
  /** "firefox 162.0" */
  name;

  /**
   * @param {object} o
   * @param {string} [o.dir] the images. Without them, nothing is served
   * @param {string[]} [o.mounts] directories, as for web/serve.js
   * @param {object} [o.prefs] for Firefox
   * @param {string[]} [o.args] for Chromium
   * @param {boolean} [o.headless]
   * @param {boolean} [o.anyCertificate] also those that nobody vouches for
   */
  static async launch({ dir, terminal = "target/terminal", mounts = [], prefs = {}, args = [], headless = true, anyCertificate = false }) {
    const b = new Browser();
    const { CHROMIUM, CHROMIUM_FLAGS, FIREFOX, SITE } = process.env;
    const here = (f) => new URL(f, import.meta.url).pathname;
    if (dir) {
      const server = SITE ? [here("static-server.js"), SITE, JSON.stringify({ at: "/some/where/" })]
        : [here("serve.js"), "--port", "0", "--dir", dir, "--terminal", terminal, ...mounts.flatMap((m) => ["--mount", m])];
      const [, url] = await start("node", server, /(http:\S+)\//);
      b.#url = url.replace("localhost", "127.0.0.1");
    }
    const [program, options] = CHROMIUM ? ["chromedriver", [`--port=${b.#port}`, "--log-level=OFF"]] : ["geckodriver", ["--port", String(b.#port), "--log", "fatal"]];
    const driver = spawn(program, options, { stdio: ["ignore", "ignore", "inherit"] });
    driver.on("error", () => {}); // said below
    kids.push(driver);
    for (let i = 0; !(await b.#wd("GET", "/status").catch(() => false)); i++) {
      if (i === 1200) throw new Error(`${program} does not answer. Is it on PATH?`);
      await new Promise((r) => setTimeout(r, 100));
    }
    const wanted = CHROMIUM
      ? { "goog:chromeOptions": { binary: CHROMIUM, args: [...(headless ? ["--headless=new"] : []), "--window-size=1100,860", "--no-first-run", ...(process.getuid() === 0 ? ["--no-sandbox"] : []), ...(CHROMIUM_FLAGS?.split(" ") ?? []), ...args] } }
      : { browserName: "firefox", "moz:firefoxOptions": { args: [...(headless ? ["-headless"] : []), "--width=1100", "--height=760"], prefs, ...(FIREFOX && { binary: FIREFOX }) } };
    const s = await b.#wd("POST", "/session", { capabilities: { alwaysMatch: { ...wanted, acceptInsecureCerts: anyCertificate } } });
    b.#session = `/session/${s.sessionId}`;
    b.name = `${s.capabilities.browserName} ${s.capabilities.browserVersion}`;
    return b;
  }

  async #wd(method, path, body) {
    const r = await fetch(`http://127.0.0.1:${this.#port}${path}`, { method, headers: { "Content-Type": "application/json" }, body: body && JSON.stringify(body) });
    const { value } = await r.json();
    if (value?.error) throw new Error(`${value.error}: ${value.message}`);
    return value;
  }
  #act(source) {
    return this.#wd("POST", `${this.#session}/actions`, { actions: [{ id: source.type, ...source }] });
  }

  async open(path) {
    const ours = path.startsWith("/");
    await this.#wd("POST", `${this.#session}/url`, { url: ours ? this.#url + path : path });
    // The first visit to a plain server loads the page again: web/jarvis/isolate.js.
    while (ours && process.env.SITE && !(await this.js("return crossOriginIsolated").catch(() => false))) await new Promise((r) => setTimeout(r, 20));
  }
  /** Runs the body of a function in the page. It may return a promise. */
  js(script, ...args) {
    return this.#wd("POST", `${this.#session}/execute/sync`, { script, args });
  }
  /** Opens another tab and goes there, or goes to one, or closes this one. */
  async tab(which) {
    if (!which) which = (await this.#wd("POST", `${this.#session}/window/new`, { type: "tab" })).handle;
    if (which === "close") await this.#wd("DELETE", `${this.#session}/window`);
    else await this.#wd("POST", `${this.#session}/window`, { handle: which });
    return which;
  }
  get thisTab() {
    return this.#wd("GET", `${this.#session}/window`);
  }
  /** Presses keys, wherever the focus is, with some held down. */
  keys(text, ...held) {
    const press = [...text].flatMap((value) => [{ type: "keyDown", value }, { type: "keyUp", value }]);
    const mods = (type) => held.map((k) => ({ type, value: KEY[k] }));
    return this.#act({ type: "key", actions: [...mods("keyDown"), ...press, ...mods("keyUp")] });
  }
  /** Says yes to what the page asks with confirm(). */
  accept() {
    return this.#wd("POST", `${this.#session}/alert/accept`, {});
  }
  /** Clicks on an element, given by an expression in the page. */
  async click(element) {
    const e = await this.js(`return ${element}`);
    await this.#wd("POST", `${this.#session}/element/${Object.values(e)[0]}/click`, {});
  }
  /** Runs a script in every page before its own. Only in Chromium. */
  preload(source) {
    return this.#wd("POST", `${this.#session}/goog/cdp/execute`, { cmd: "Page.addScriptToEvaluateOnNewDocument", params: { source } });
  }
  /** Drags the mouse from one point of the page to another. */
  drag([x0, y0], [x1, y1]) {
    const move = (x, y) => ({ type: "pointerMove", duration: 0, x: Math.round(x), y: Math.round(y) });
    const button = (type) => ({ type, button: 0 });
    return this.#act({ type: "pointer", actions: [move(x0, y0), button("pointerDown"), move((x0 + x1) / 2, y1), move(x1, y1), button("pointerUp")] });
  }
  wheel(x, y, deltaY) {
    return this.#act({ type: "wheel", actions: [{ type: "scroll", x, y, deltaX: 0, deltaY }] });
  }
  async screenshot(file) {
    await writeFile(file, Buffer.from(await this.#wd("GET", `${this.#session}/screenshot`), "base64"));
  }
  async close() {
    if (this.#session) await this.#wd("DELETE", this.#session).catch(() => {});
    endAll();
  }
}
/** Stops the programs that launch() started, also if it failed. */
export function endAll() {
  for (const k of kids) k.kill();
}
