// Uses the page of examples/terminals as a person would, in a real browser:
//   node web/check-terminals.js PROGRAM [--shots DIR]
// where PROGRAM serves it, as `nix build` makes there. web/webdriver.js says what else it needs.
import { parseArgs } from "node:util";
import { results, sleep } from "./check-page.js";
import { PROMPT } from "./prompt.js";
import { Browser, KEY, endAll, start } from "./webdriver.js";

const { values: { shots }, positionals: [program] } = parseArgs({ allowPositionals: true, options: { shots: { type: "string" } } });
const { ok, count } = results();
const [, url] = await start(program, ["--port", "0"], /(http:\S+)/);
const b = await Browser.launch({});

const PANE = "[...document.querySelectorAll('.pane')].find((p) => p.querySelector('span').textContent === 'Terminal ' + N)";
const pane = (n) => PANE.replace("N", n);
const log = (n) => b.js(`return ${pane(n)}?.terminal?.log ?? ''`);
const size = (n) => b.js(`const { cols, rows } = ${pane(n)}.terminal.size; return rows + ' ' + cols`);
const names = () => b.js("return [...document.querySelectorAll('.pane header span')].map((e) => e.textContent.replace('Terminal ', '')).join(' ')");
const status = () => b.js("return document.getElementById('status').textContent");
const full = () => b.js("return document.getElementById('add').disabled");
const add = () => b.click("document.getElementById('add')");
/** Waits until something is as wanted. The limit is only for what never comes. */
async function until(what, get, want) {
  let got;
  for (const end = Date.now() + 600_000; (got = await get()) !== want; await sleep(30))
    if (Date.now() > end) throw new Error(`waited too long for ${what}: got ${got}, want ${want}. The page says: ${await status()}`);
  ok(got, want, what);
}
const prompt = (n) => until(`terminal ${n} has a shell`, async () => PROMPT.test(await log(n)), true);
/** Types a command at the end of what a terminal shows, after a click there, and returns what it prints. */
async function run(n, line) {
  await b.click(`${pane(n)}.querySelector('.screen')`);
  const { length } = await log(n);
  await b.keys(line + KEY.Enter);
  const after = async () => (await log(n)).slice(length).replace(/\r|\x1b\[\?2004[hl]/g, "").split("\n").slice(1);
  for (const end = Date.now() + 600_000; !PROMPT.test((await after()).join("\n")); await sleep(30))
    if (Date.now() > end) throw new Error(`waited too long for ${line}: ${await log(n)}`);
  return (await after()).slice(0, -1).join("\n");
}

try {
  await b.open(`${url}/?log`);
  await prompt(1);
  await prompt(2);
  ok(await status(), "2 terminals on one machine", "the page says so");
  await run(1, "mine=first; cd /tmp; echo hello > /tmp/shared");
  await run(2, "mine=second");
  ok(await run(1, "echo $mine $PWD"), "first /tmp", "each has a shell of its own");
  ok(await run(2, "echo $mine $PWD; cat /tmp/shared"), "second /home/user\nhello", "and both are on one machine");
  ok(await run(1, "stty size"), await size(1), "a shell knows the size of its terminal");

  const before = await size(1);
  await add();
  await prompt(3);
  await until("a third makes the others smaller", async () => (await size(1)) !== before, true);
  ok(await run(1, "stty size"), await size(1), "and their shells hear of it");
  await run(3, "ls --color /");
  if (shots) await b.screenshot(`${shots}/terminals.png`);

  await b.click(`${pane(2)}.querySelector('button')`);
  await until("closing one leaves the others", names, "1 3");
  // The other names there are ptmx and the two that are left.
  ok(await run(1, "until [ $(ls /dev/pts | wc -l) = 3 ]; do sleep 0.1; done; echo $mine"), "first", "with their shells, and ends its own");
  await b.click(`${pane(3)}.querySelector('.screen')`);
  await b.keys("exit" + KEY.Enter);
  await until("a shell that ends takes its terminal with it", names, "1");
  const columns = (size) => Number(size.split(" ")[1]);
  await until("the last one gets all the room", async () => columns(await size(1)) > columns(before), true);
  await b.keys("echo typed > /tmp/typed" + KEY.Enter);
  ok(await run(1, "cat /tmp/typed; stty size"), `typed\n${await size(1)}`, "and the keys");

  // As many as the machine takes.
  for (let n = 4; !(await full()); n++) await add();
  ok(await status(), "48 terminals on one machine, and it takes no more", "there is a limit, which the page knows");
  await prompt(50);
  ok(await run(50, "echo $mine; ls /dev/pts | wc -l"), "\n49", "and all of them run");
  await b.click(`${pane(20)}.querySelector('button')`);
  await until("after closing one, there is room for another", full, false);
  await add();
  await prompt(51);

  await b.click(`${pane(1)}.querySelector('.screen')`);
  await b.keys("doas poweroff -f" + KEY.Enter);
  await until("when the machine stops, the page says so", status, "the machine has stopped");
  ok([await names(), await full()], ["", true], "and has no terminals, and no button for one");
} catch (e) {
  console.log(`FAIL ${e.message}`);
  count.failed++;
}
await b.close();
endAll();
console.log(`terminals: ${count.failed} failed`);
process.exit(count.failed ? 1 : 0);
