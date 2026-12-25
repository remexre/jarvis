// Uses the page's terminal in a real Firefox as a person would, with keys, the mouse
// and the clipboard, and checks what comes of it:
//   node web/check-terminal.mjs [--dir target/cheri] [--shots DIR]
// web/webdriver.mjs says what it needs.
import { parseArgs } from "node:util";
import { Browser, KEY, endAll } from "./webdriver.mjs";

const { values: o } = parseArgs({
  options: { dir: { type: "string", default: "target/cheri" }, terminal: { type: "string" }, shots: { type: "string" } },
});
let failed = 0;
let b;
const shot = (name) => o.shots && b.screenshot(`${o.shots}/${name}.png`);

/** The rows that show, without the empty ones at the end. */
const rows = () => b.js(`
  if (!globalThis.term) return [];
  const { ghostty: t, size } = term, { active } = t.buffer, all = [];
  for (let y = 0; y < size.rows; y++) all.push(active.getLine(active.viewportY + y)?.translateToString().trimEnd() ?? "");
  while (all.at(-1) === "") all.pop();
  return all;`);
/** Waits until what `get` gets passes a check, and complains if it does not. */
async function wait(what, get, check) {
  let got;
  for (const end = Date.now() + 10_000; Date.now() < end; await new Promise((r) => setTimeout(r, 30)))
    if (check((got = await get()))) return console.log(`ok    ${what}`);
  failed++;
  console.log(`FAIL  ${what}. There is:\n${got.slice(-12).join("\n")}`);
}
const see = (what, check) => wait(what, rows, check);
const same = (what, get, ...want) => wait(what, get, (got) => got.join() === want.join());
const PROMPT = "~ #";
/** The rows from the last command that starts like this, once it has ended. */
const after = (all, command) => {
  const at = all.findLastIndex((l) => l.startsWith(`${PROMPT} ${command}`));
  return at >= 0 && all.at(-1) === PROMPT ? all.slice(at + 1, -1) : undefined;
};
const says = (command, ...want) => (all) => after(all, command)?.join("\n") === want.join("\n");
const run = (line) => b.keys(line + KEY.Enter);
const pieces = () => b.js(`return performance.getEntriesByType("resource").map((e) => /iosevka-term-(.*)\\.woff2/.exec(e.name)?.[1]).filter(Boolean).sort()`);
const point = (x, text) => b.js(`
  const r = document.querySelector("#screen canvas").getBoundingClientRect(), { size } = term;
  return [r.left + (r.width * (arguments[0] + .5)) / size.cols, r.top + (r.height * (arguments[1] + .5)) / size.rows];`,
  x, text);

try {
  // Lets the test read the clipboard, and write it, without a person's click.
  const prefs = { "dom.events.testing.asyncClipboard": true };
  b = await Browser.launch({ dir: o.dir, terminal: o.terminal, prefs });
  await b.open("/");
  await see("a prompt", (all) => all.at(-1) === PROMPT);

  await run(`echo helo wrld${KEY.Left.repeat(3)}o`);
  await see("typing, and editing with the arrows", says("echo helo world", "helo world"));
  await same("only the letters of the font were fetched", pieces, "regular-latin");
  await run("printf '\\316\\273 \\342\\224\\200 \\344\\270\\255| \\033[1mbold\\033[m\\n'");
  await see("Greek, a line, a wide character and bold", says("printf", "λ ─ 中| bold"));
  // The line is drawn, not a character of the font, which has no Chinese either.
  await same("their pieces came when they showed", pieces, "bold-latin", "regular-greek", "regular-latin");

  await run("sleep 100");
  await b.keys("c", "Control");
  await see("^C", says("sleep 100", "^C"));
  await b.keys("echo one two three");
  await b.keys("b", "Alt");
  await b.keys("w", "Control");
  await run("");
  await see("Alt-b and ^W", says("echo one three", "one three"));

  const write = (text) => b.js("return navigator.clipboard.writeText(arguments[0])", text);
  await write("echo päste 日本\necho again");
  await b.keys("v", "Control");
  // bash holds pasted lines until Enter. BusyBox's shell has run the first by then.
  await see("^V pastes lines", (all) => ["echo again", `${PROMPT} echo again`].includes(all.at(-1)));
  await run("");
  await see("and they run", (all) => all.includes("päste 日本") && all.includes("again"));

  await run("echo pick this one");
  await see("a line to select", says("echo pick", "pick this one"));
  const y = (await rows()).findLastIndex((l) => l === "pick this one");
  await b.drag(await point(5, y), await point(8.4, y));
  await same("the mouse selects and copies", async () => [await b.js("return navigator.clipboard.readText()")], "this");
  await shot("selection");

  await run("seq 300");
  await see("much output", (all) => all.at(-2) === "300");
  await b.wheel(300, 300, -1000);
  await see("the wheel scrolls back", (all) => all.at(-1) !== PROMPT && all.length > 10);
  await shot("scrollback");
  await b.keys("#");
  await see("a key comes back to the end", (all) => all.at(-1) === `${PROMPT} #`);
  await run("");

  const size = async () => Object.values(await b.js("return term.size")).reverse().join(" ");
  await run("stty size");
  await see("the guest has the size", says("stty size", await size()));
  await run("sh -c 'trap \"stty size; exit\" WINCH; while :; do sleep 1; done'");
  await b.js("document.body.style.width = '600px'; document.body.style.height = '400px'");
  await new Promise((r) => setTimeout(r, 500));
  const small = await size();
  await see("programs hear of a new one", (all) => all.at(-2) === small);
  await run("vi /init");
  await see("vi takes the whole of it", (all) => `${all.length}` === small.split(" ")[0] && /^- \/init 1\//.test(all.at(-1)));
  await shot("vi");
  await b.js("document.body.style.width = document.body.style.height = ''");
  await run(":q!");
  await see("and gives it back", (all) => all.at(-1) === PROMPT && all.some((l) => l.endsWith("vi /init")));
  await same("the machine still runs", async () => [await b.js("return document.getElementById('status').textContent")], "running");
  console.log(`terminal: ${failed} failed, in ${b.name}`);
} catch (e) {
  console.error(e);
  failed++;
}
await b?.close();
endAll();
process.exit(failed ? 1 : 0);
