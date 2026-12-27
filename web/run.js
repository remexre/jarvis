// Runs ELF images on the wasm build under Node:
//   node web/run.js [--max-steps N] FILE...
import { readFile } from "node:fs/promises";
import { Jarvis } from "./jarvis/hart.js";

const wasm = new URL("../target/wasm32-unknown-unknown/release/jarvis_wasm.wasm", import.meta.url);
const module = await WebAssembly.compile(await readFile(wasm));
let max = 200_000_000;
const files = [];
for (let i = 2; i < process.argv.length; i++) {
  if (process.argv[i] === "--max-steps") max = Number(process.argv[++i]);
  else files.push(process.argv[i]);
}

let failed = 0;
for (const file of files) {
  const j = await Jarvis.create(module, { ramMiB: 16 });
  j.loadElf(await readFile(file));
  const start = performance.now();
  let steps = 0;
  while (j.exitCode === undefined && steps < max) {
    steps += j.run(1_000_000);
    j.setTime(Math.floor((performance.now() - start) * 10_000));
    process.stdout.write(j.readConsole());
  }
  const rate = steps / (performance.now() - start) / 1000;
  const ok = j.exitCode === 0;
  if (!ok) failed++;
  console.log(
    ok ? `ok   ${file} (${steps} steps, ${rate.toFixed(0)} million/s)`
       : `FAIL ${file}: ${j.exitCode === undefined ? "still running" : `exit code ${j.exitCode}`}`,
  );
  j.destroy();
}
console.log(`${files.length - failed} passed, ${failed} failed`);
process.exitCode = failed ? 1 : 0;
