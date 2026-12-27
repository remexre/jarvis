// Compares compiled code with the interpreter on random programs (crates/jitcheck):
//   node scripts/check-jit.mjs [--seed N] [--tests N] [--keep-going N] [--refuse] [--wasm FILE]
// With --refuse, half of the programs run out of permission to compile on the way.
// For a difference it looks for the first step at which there is one.
import { readFile } from "node:fs/promises";
import { parseArgs } from "node:util";
import { jitImports } from "../web/jarvis/hart.js";

const { values: o } = parseArgs({
  options: {
    seed: { type: "string", default: "0" },
    tests: { type: "string", default: "10000" },
    "keep-going": { type: "string", default: "1" },
    refuse: { type: "boolean", default: false },
    wasm: { type: "string", default: "target/wasm32-unknown-unknown/release/jarvis_jitcheck.wasm" },
  },
});
let x;
const jit = jitImports(() => x);
const load = jit.load;
let modules = 0;
let left = Infinity;
jit.load = (...a) => {
  if (left-- <= 0) return false;
  modules++;
  if (!load(...a)) throw new Error("a module that is not one");
  return true;
};
const wasm = await WebAssembly.compile(await readFile(o.wasm));
let c;
let steps = 0;
let differ = 0;
let skipped = 0;
const first = Number(o.seed);
const end = first + Number(o.tests);
let seed = first;
for (; seed < end && differ < Number(o["keep-going"]); seed++) {
  if ((seed - first) % 500 === 0) {
    // Node gets slow with too many modules in one table.
    x = (await WebAssembly.instantiate(wasm, { jit })).exports;
    c = x.check_new();
  }
  if (o.refuse) left = seed % 20;
  const ran = x.check_run(c, BigInt(seed), 1e6);
  if (ran >= 0) {
    steps += ran;
    continue;
  }
  if (ran === -(2 ** 31)) {
    skipped++;
    continue;
  }
  differ++;
  left = Infinity;
  // It need not differ with each number of steps after the first, but mostly it does.
  let [good, bad] = [0, -1 - ran];
  while (bad - good > 1) {
    const max = (good + bad) >> 1;
    if (x.check_run(c, BigInt(seed), max) < 0) bad = max;
    else good = max;
  }
  x.check_run(c, BigInt(seed), bad);
  const [at, length] = new Uint32Array(new BigUint64Array([x.check_report(c)]).buffer);
  const report = new Uint8Array(x.memory.buffer, at, length);
  console.log(`seed ${seed}: interpreted (as "core") and compiled (as "sail") differ after ${bad} steps\n${new TextDecoder().decode(report)}`);
}
console.log(`${steps} steps in ${seed - first} tests, ${modules} functions compiled: ${differ} differ, ${skipped} left out since they wrote page tables`);
process.exitCode = differ ? 1 : 0;
