// What tests of the page have in common: web/check-home.mjs, web/check-folder.mjs.
import { PROMPT } from "./prompt.mjs";

/** `ok(got, want, what)` prints a line, and `count.failed` says how many were not. */
export function results() {
  const count = { failed: 0 };
  const ok = (got, want, what) => {
    const same = JSON.stringify(got) === JSON.stringify(want);
    if (!same) count.failed++;
    console.log(same ? `ok   ${what}` : `FAIL ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  };
  return { ok, count };
}
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** The guest in the page that a Browser of web/webdriver.mjs has open. */
export function guest(b) {
  const log = () => b.js("return globalThis.term?.log ?? ''");
  const status = () => b.js("return document.getElementById('status').textContent");
  // The limits are only for what never comes: other tests may keep every processor here busy.
  async function until(what, f, seconds = 600) {
    for (const end = Date.now() + 1000 * seconds; ; await sleep(30)) {
      const r = await f();
      if (r) return r;
      if (Date.now() > end) throw new Error(`waited too long for ${what}. The page says: ${await status()}\n${await log()}`);
    }
  }
  const prompt = (seconds) => until("a prompt", async () => PROMPT.test(await log()), seconds);
  async function start(path = "/?log") {
    await b.open(path);
    await until("the machine", async () => /^(running|Error|.*damaged)/.test(await status()));
    await prompt();
    // The same shell and programs whether or not there are disks with others.
    const { length } = await log();
    await type("export PATH=/bin:$PATH; exec sh");
    await until("another shell", async () => {
      const [, after] = (await log()).slice(length).split("exec sh");
      return after && PROMPT.test(after);
    });
  }
  const type = (line) => b.js("machine.type(new TextEncoder().encode(arguments[0] + '\\r'))", line);
  /**
   * Runs a command in the guest, and returns what it prints, but not the kernel's messages,
   * nor what bash tells the terminal about pasting.
   */
  async function sh(line, seconds) {
    const { length } = await log();
    await type(line);
    await until(line, async () => (await log()).length > length + line.length, seconds);
    await prompt(seconds);
    const out = (await log()).slice(length).replace(/\r|\x1b\[\?2004[hl]/g, "").replace(/^\[ *\d+\.\d+\] .*\n/gm, "");
    return out.slice(out.indexOf("\n") + 1, out.lastIndexOf("\n") + 1).trim();
  }

  // The menu of web/files-panel.mjs.
  const openMenu = () => b.js("document.querySelector('.files').open = true");
  const menu = () => b.js("return document.querySelector('.files > div').textContent");
  /** Presses a button there, once it is there. Not at once, since it may ask something. */
  const press = (label) =>
    until(`the button ${label}`, () => b.js(`const e = [...document.querySelectorAll('.files button')].find((e) => e.textContent === arguments[0]);
      if (e) setTimeout(() => e.click()); return Boolean(e)`, label));
  return { log, status, until, prompt, start, type, sh, menu, press, openMenu };
}
