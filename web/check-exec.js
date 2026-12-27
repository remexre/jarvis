// Runs programs in the guest from outside it, under Node or in a real browser:
//   node web/check-exec.js [--dir target/cheri] [--page]
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { boot, loadImages } from "./jarvis/index.js";
import { test } from "./exectest.js";
import { test as testTerminals, testEnd } from "./openterminaltest.js";
import { Browser, endAll } from "./webdriver.js";
import { guest } from "./check-page.js";

const { values: o } = parseArgs({ options: { dir: { type: "string", default: "target/cheri" }, page: { type: "boolean", default: false } } });
const wasm = new URL("../target/wasm32-unknown-unknown/release/jarvis_wasm.wasm", import.meta.url);
let lines;
if (o.page) {
  const b = await Browser.launch({ dir: o.dir });
  await b.open("/?log");
  await guest(b).until("the machine", async () => /^running/.test(await guest(b).status()));
  lines = await b.js('return Promise.all(["/openterminaltest.js", "/exectest.js"].map((f) => import(f))).then(async ([t, e]) => [...(await t.test(machine)), ...(await e.test(machine))])');
  await b.close();
  endAll();
} else {
  // Several from the same images, and at the same time.
  const images = await loadImages(pathToFileURL(`${o.dir}/`), { wasm });
  const t0 = performance.now();
  const machines = await Promise.all([1, 2, 3].map(() => boot({ images })));
  const names = await Promise.all(machines.map(async (m, i) => {
    await m.writeFile("/tmp/me", `machine ${i}`);
    return (await m.exec("cat /tmp/me")).stdout;
  }));
  const good = names.every((n, i) => n === `machine ${i}`);
  lines = [`${good ? "ok  " : "FAIL"} three machines at once, each with files of its own, after ${((performance.now() - t0) / 1000).toFixed(1)}s`];
  machines[1].terminate();
  const plain = await boot({ images, jsProcesses: false });
  const js = await plain.exec(["js", "-e", "console.log('here')"]);
  lines.push(`${js.code !== 0 && !js.stdout && /no JavaScript processes/.test(js.stderr) ? "ok  " : "FAIL"} without JavaScript processes, starting one fails: ${js.stderr.trim()}`);
  plain.terminate();
  // These have no console that anybody looks at.
  const terminals = await testTerminals(machines[0]);
  lines.push(...terminals, await testEnd(machines[2], () => (machines[2].stop(), machines[2].stopped)));
  await machines[1].stopped;
  lines.push(...(await test(machines[0])));
}
console.log(lines.join("\n"));
const failed = lines.filter((l) => l.startsWith("FAIL")).length;
console.log(`exec: ${failed} failed`);
process.exit(failed ? 1 : 0);
