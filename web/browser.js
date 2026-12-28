// Boots the page in a real Firefox and types at it, by WebDriver:
//   node web/browser.js FILE [--dir target/cheri] [--path /?QUERY] [--shot PNG]
//                        [--timeout SECONDS] [--mount DIR[:/PATH][:ro]]...
//                        [--url URL, of a page that is served already]
// types the lines of FILE, one at each shell prompt, and prints the console. A line
// like ^C is pressed half a second after the one before it, prompt or not. The
// expression in a line like "js: 1 + 1" is evaluated in the page and printed, at the
// prompt, and with "now:" also half a second after the line before.
// web/webdriver.js says what it needs.
import { readFile } from "node:fs/promises";
import { parseArgs } from "node:util";
import { PROMPT } from "./prompt.js";
import { Browser, KEY, endAll } from "./webdriver.js";

const { values: o, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    dir: { type: "string", default: "target/cheri" },
    path: { type: "string", default: "/" },
    url: { type: "string" },
    shot: { type: "string" },
    mount: { type: "string", multiple: true, default: [] },
    timeout: { type: "string", default: "60" },
  },
});
const lines = positionals[0] ? (await readFile(positionals[0], "utf8")).split("\n").filter(Boolean) : [];

let b;
/** Real key events, so that the terminal is tested too. */
async function type(text, ...held) {
  await b.js("term.focus()");
  await b.keys(text, ...held);
}

let failed = false;
try {
  b = await Browser.launch({ dir: o.url ? undefined : o.dir, mounts: o.mount });
  const t0 = performance.now();
  // With "log", the page keeps what the guest says.
  const page = o.url ?? o.path;
  await b.open(`${page}${page.includes("?") ? "&" : "?"}log`);
  const end = Date.now() + 1000 * Number(o.timeout);
  let at = 0; // how much of the console has been seen
  let ready;
  for (;;) {
    const [text, status] = await b.js("return [globalThis.term?.log ?? '', document.getElementById('status').textContent]");
    process.stdout.write(text.slice(at));
    const fresh = at < text.length;
    at = text.length;
    if (/stopped|Error/.test(status)) {
      console.log(`\n${b.name}: ${status}`);
      failed = !status.includes("stopped with code 0");
      break;
    }
    if (Date.now() > end) throw new Error(`timed out; the page says: ${status}`);
    const evaluate = async () => console.log(`\npage: ${await b.js(`return String(${lines.shift().replace(/^\w+:/, "")})`)}`);
    if (ready && /^(\^[A-Z]$|now:)/.test(lines[0])) {
      await new Promise((r) => setTimeout(r, 500));
      if (lines[0][0] === "^") await type(lines.shift()[1].toLowerCase(), "Control");
      else await evaluate();
    } else if (PROMPT.test(text) && (fresh || !ready)) {
      ready ??= performance.now() - t0;
      while (lines[0]?.startsWith("js:")) await evaluate();
      if (o.shot && !lines.length) await b.screenshot(o.shot);
      if (!lines.length) {
        await b.js("machine.type(new TextEncoder().encode('exit\\r'))");
        continue;
      }
      await type(lines.shift() + KEY.Enter);
    } else await new Promise((r) => setTimeout(r, 30));
  }
  console.log(`first prompt ${(ready / 1000).toFixed(1)}s after opening the page`);
} catch (e) {
  console.error(String(e));
  failed = true;
}
await b?.close();
endAll();
process.exitCode = failed ? 1 : 0;
process.exit();
