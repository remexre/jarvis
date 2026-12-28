// Uses the page's terminal in a real Firefox as a person would, with keys, the mouse
// and the clipboard, and checks what comes of it:
//   node web/check-terminal.js [--dir target/cheri] [--shots DIR]
// web/webdriver.js says what it needs.
import { parseArgs } from "node:util";
import { Browser, KEY, endAll } from "./webdriver.js";

const { values: o } = parseArgs({
  options: { dir: { type: "string", default: "target/cheri" }, terminal: { type: "string" }, shots: { type: "string" } },
});
let failed = 0;
let b;
const shot = (name) => o.shots && b.screenshot(`${o.shots}/${name}.png`);

/** The rows that show, without the empty ones at the end, of the console or of terminal number `n` below. */
const rows = (n) => b.js(`
  const term = arguments[0] === null ? globalThis.term : more[arguments[0]].term;
  if (!term) return [];
  const { ghostty: t, size } = term, { active } = t.buffer, all = [];
  for (let y = 0; y < size.rows; y++) all.push(active.getLine(active.viewportY + y)?.translateToString().trimEnd() ?? "");
  while (all.at(-1) === "") all.pop();
  return all;`, n ?? null);
/**
 * Waits until what `get` gets passes a check, and complains if it does not. The limit is only
 * for what never comes: other tests may keep every processor here busy.
 */
async function wait(what, get, check, seconds = 60) {
  let got;
  for (const end = Date.now() + 1000 * seconds; Date.now() < end; await new Promise((r) => setTimeout(r, 30)))
    if (await check((got = await get()))) return console.log(`ok    ${what}`), true;
  failed++;
  console.log(`FAIL  ${what}. There is:\n${got.slice(-12).join("\n")}`);
  return false;
}
const see = (what, check, seconds) => wait(what, () => rows(), check, seconds);
const seeIn = (n, what, check) => wait(what, () => rows(n), check);
const same = (what, get, ...want) => wait(what, get, (got) => got.join() === want.join());
const PROMPT = "user@jarvis ~ $";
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
  if (!(await see("a prompt", (all) => all.at(-1) === PROMPT, 600))) throw new Error("nothing else can work");

  await run(`echo helo wrld${KEY.Left.repeat(3)}o`);
  await see("typing, and editing with the arrows", says("echo helo world", "helo world"));
  await same("only the letters of the font were fetched, bold ones for the prompt", pieces, "bold-latin", "regular-latin");
  await run("printf '\\316\\273 \\342\\224\\200 \\344\\270\\255| \\033[1mbold\\033[m\\n'");
  await see("Greek, a line, a wide character and bold", says("printf", "λ ─ 中| bold"));
  // The line is drawn, not a character of the font, which has no Chinese either.
  await same("their pieces came when they showed", pieces, "bold-latin", "regular-greek", "regular-latin");

  // Before a program has the terminal, keys like ^C go to the shell.
  const ready = (program) => run(`sh -c 'echo ready; exec ${program}'`).then(() => see(`${program} runs`, (all) => all.at(-1) === "ready"));
  await ready("sleep 1000");
  await b.keys("c", "Control");
  await see("^C", says("sh -c", "ready", "^C"));
  await b.keys("echo one two three");
  await b.keys("b", "Alt");
  await b.keys("w", "Control");
  await run("");
  await see("Alt-b and ^W", says("echo one three", "one three"));

  const write = (text) => b.js("return navigator.clipboard.writeText(arguments[0])", text);
  await write("echo päste 日本\necho again");
  await b.keys("V", "Control", "Shift");
  // bash holds pasted lines until Enter. BusyBox's shell has run the first by then.
  await see("Ctrl-Shift-V pastes lines", (all) => ["echo again", `${PROMPT} echo again`].includes(all.at(-1)));
  await run("");
  await see("and they run", (all) => all.includes("päste 日本") && all.includes("again"));

  // The clipboard is full, but this has to reach od, by way of a terminal that takes
  // ^V for "the next key as it is", so twice.
  await ready("od -c");
  await b.keys("v", "Control");
  await b.keys("v", "Control");
  await run("");
  await b.keys("d", "Control");
  await see("^V goes to the program", (all) => after(all, "sh -c")?.some((l) => /^0000000 +026 +\\n$/.test(l)));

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
  await see("and enter gets another prompt", (all) => all.at(-1) === PROMPT);

  const size = async () => Object.values(await b.js("return term.size")).reverse().join(" ");
  const large = await size();
  await run("stty size");
  await see("the guest has the size", says("stty size", large));
  await run("sh -c 'trap \"stty size; exit\" WINCH; echo ready; while :; do sleep 1; done'");
  await see("a program that waits for that", (all) => all.at(-1) === "ready");
  await b.js("document.body.style.width = '600px'; document.body.style.height = '400px'");
  await wait("the terminal gets smaller", async () => [await size()], ([now]) => now !== large);
  // In two steps, if the browser is slow.
  let small;
  for (let same = 0; same < 10; await new Promise((r) => setTimeout(r, 50))) {
    const now = await size();
    same = now === small ? same + 1 : 0;
    small = now;
  }
  await see("programs hear of a new one", (all) => all.at(-2) === small);
  await run("vi /init");
  await see("vi takes the whole of it", (all) => `${all.length}` === small.split(" ")[0] && /^"\/init" (\[readonly\] )?\d+L/.test(all.at(-1)));
  await shot("vi");
  await b.js("document.body.style.width = document.body.style.height = ''");
  await see("and again when that grows", (all) => `${all.length}` === large.split(" ")[0] && /1,1 +Top$/.test(all.at(-1)));
  await run(":q!");
  await see("and gives it back", (all) => all.at(-1) === PROMPT && all.some((l) => l.endsWith("vi /init")));
  await same("the terminal is large again", async () => [await size()], large);
  // The shell hears of it, and draws its prompt again.
  await new Promise((r) => setTimeout(r, 500));

  await run("tmux");
  await see("tmux", (all) => all.at(-1)?.startsWith("[0] 0:bash*") && all[0] === PROMPT);
  await b.keys("b", "Control");
  await b.keys("%");
  await see("splits its window", (all) => all.slice(0, -1).every((l) => l.includes("│")) && / │user@jarvis ~ \$$/.test(all[0]));
  await run("tmux set -g mouse on; vi -c 'syntax on' /init");
  await see("vi in one half", (all) => all.some((l) => /│"\/init" (\[readonly\] )?\d+L/.test(l)));
  await shot("tmux");
  await b.drag(await point(3, 9), await point(3, 9));
  await run("echo here");
  await see("a click goes to the other", (all) => all.some((l) => /^here +│/.test(l)));
  await b.js("document.body.style.width = '600px'; document.body.style.height = '400px'");
  await see("all of it follows the page", (all) => `${all.length}` === small.split(" ")[0] && all.at(-1)?.startsWith("[0] 0:"));
  await b.js("document.body.style.width = document.body.style.height = ''");
  await same("and grows again", async () => [await size()], large);
  await run("tmux kill-server");
  await see("the end of tmux", (all) => all.at(-1) === PROMPT && all.some((l) => l.startsWith("[server exited]")));

  // Colors, by the pixels in the middle of cells that are filled with them.
  await b.js("term.write(arguments[0])", `\x1b[2J\x1b[H${Array.from({ length: 256 }, (_, i) => `\x1b[48;5;${i}m \x1b[m${i % 16 === 15 ? "\r\n" : ""}`).join("")}` +
    "█\x1b[34m█\x1b[1m█\x1b[94m█\x1b[m █  \r\n");
  const pixels = (...cells) => b.js(`
    const canvas = document.querySelector("#screen canvas"), { size } = term;
    const [w, h] = [canvas.width / size.cols, canvas.height / size.rows];
    return arguments[0].map(([x, y]) => [...canvas.getContext("2d").getImageData(Math.floor(w * (x + .5)), Math.floor(h * (y + .5)), 1, 1).data]
      .slice(0, 3).map((v) => v.toString(16).padStart(2, "0")).join(""));`, cells);
  const hex = (...rgb) => rgb.map((v) => v.toString(16).padStart(2, "0")).join("");
  const ansi = ["000000", "cd0000", "00cd00", "cdcd00", "0000ff", "cd00cd", "00cdcd", "e5e5e5", "7f7f7f", "ff0000", "00ff00", "ffff00", "007fff", "ff00ff", "00ffff", "ffffff"];
  const step = (n) => (n ? 55 + 40 * n : 0);
  const cube = Array.from({ length: 216 }, (_, i) => hex(step(Math.floor(i / 36)), step(Math.floor(i / 6) % 6), step(i % 6)));
  const greys = Array.from({ length: 24 }, (_, i) => hex(...Array(3).fill(8 + 10 * i)));
  await same("the 256 colors", () => pixels(...Array.from({ length: 256 }, (_, i) => [i % 16, i >> 4])), ...ansi, ...cube, ...greys);
  await same("text, blue, bold blue, bright blue, and the background", () => pixels([0, 16], [1, 16], [2, 16], [3, 16], [4, 16]), "ffffff", "0000ff", "0000ff", "007fff", "000000");
  await same("the cursor", () => pixels([0, 17]), "ffffff");
  await b.drag(await point(4, 16), await point(6.4, 16));
  await same("a selection", () => pixels([4, 16], [5, 16]), "ffffff", "000000");
  await shot("colors");
  // More terminals below that one, which are typed into where one clicks.
  await run("clear");
  await b.js(`
    window.more = [];
    const row = document.createElement("div");
    row.style.cssText = "display: flex; height: 55%";
    document.body.append(row);
    return import("./jarvis/term.js").then(async ({ Terminal }) => {
      window.openMore = async (width, options) => {
        const element = document.createElement("div");
        element.style.width = width;
        row.append(element);
        const term = await Terminal.create(element);
        const shell = await machine.openTerminal(term, options);
        const m = { element, term, shell };
        shell.exited.then((how) => (m.how = how), (e) => (m.how = e.message));
        return more.push(m) - 1;
      };
      await openMore("60%");
      await openMore("30%", { command: "bash", cwd: "/tmp" });
    });`);
  const clickOn = async (n) => {
    const at = await b.js("const r = more[arguments[0]].element.getBoundingClientRect(); return [r.left + 60, r.top + 60]", n);
    await b.drag(at, at);
  };
  const type = async (n, line) => (await clickOn(n), await run(line));
  const sizeIn = (n) => b.js("const { cols, rows } = more[arguments[0]].term.size; return `${rows} ${cols}`", n);
  await seeIn(0, "another terminal, with a login shell", (all) => all.at(-1) === PROMPT);
  await seeIn(1, "and one with a command", (all) => all.at(-1) === "user@jarvis /tmp $");
  const prints = (n, what, ...want) => seeIn(n, what, (all) => all.slice(-1 - want.length, -1).join("\n").replace(/pts\/\d+/, "pts/N") === want.join("\n"));
  await type(0, "tty; stty size");
  await type(1, "tty; stty size");
  await prints(0, "keys go where one has clicked", "/dev/pts/N", await sizeIn(0));
  await prints(1, "and to the other after another click, which has its own size", "/dev/pts/N", await sizeIn(1));
  await see("and none to the console", (all) => all.join() === PROMPT);
  await type(0, "vi /init");
  await seeIn(0, "vi in one", (all) => /^"\/init" (\[readonly\] )?\d+L/.test(all.at(-1)));
  await type(1, "tmux");
  await seeIn(1, "and tmux in the other", (all) => all.at(-1)?.startsWith("[0] 0:"));
  await shot("terminals");
  await b.js("more[0].element.style.width = '30%'; more[1].element.style.width = '60%'");
  const columns = async (n) => Number((await sizeIn(n)).split(" ")[1]);
  await wait("each follows its element", async () => [await columns(0), await columns(1)], ([left, right]) => left < right);
  await type(0, ":echo &lines &columns");
  await seeIn(0, "vi hears of its new size", async (all) => all.at(-1)?.startsWith(await sizeIn(0)));
  await type(1, "stty size");
  const [high, wide] = (await sizeIn(1)).split(" ");
  await seeIn(1, "and tmux of its own", (all) => all.includes(`${high - 1} ${wide}`));
  await run("tmux kill-server");
  await seeIn(1, "the end of that", (all) => all.at(-1) === "user@jarvis /tmp $" && all.at(-2) === "[server exited]");
  await run("exit 7");
  await same("leaving a shell", async () => [await b.js("return more[1].how?.code")], 7);
  await b.js("more[0].shell.close(); more[0].term.dispose(); more[0].element.remove()");
  await same("closing one with vi in it", async () => [await b.js("return more[0].how?.signal")], "SIGHUP");
  await b.js("return openMore('30%')");
  await type(2, "echo again");
  await prints(2, "and opening another", "again");
  await b.drag(await point(3, 3), await point(3, 3));
  await run("while pidof vim; do sleep 0.1; done; ls /dev/pts");
  await see("the console goes on, and nothing is left of the others", (all) => all.at(-1) === PROMPT && /^\d+ +ptmx$/.test(all.at(-2)));
  await same("the machine still runs", async () => [await b.js("return document.getElementById('status').textContent")], "running");
} catch (e) {
  console.error(e);
  failed++;
}
await b?.close();
endAll();
console.log(`terminal: ${failed} failed, in ${b?.name}`);
process.exit(failed ? 1 : 0);
