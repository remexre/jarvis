// Boots target/linux on the wasm build under Node, with the terminal as its
// console. The options are those of `jarvis-run linux`:
//   node web/run-linux.js [--ram MIB] [--max-steps N] [--counted]
//                          [--type FILE] [--append ARGS] [--dir DIR] [--disk FILE]
//                          [--no-disks] [--ahead]
// With --ahead, what a page compiles while the guest is idle is compiled first of all.
// Ctrl-] stops the machine.
import { readFile } from "node:fs/promises";
import { parseArgs } from "node:util";
import { fileDisks } from "./jarvis/file-disks.js";
import { Jarvis } from "./jarvis/hart.js";
import { PROMPT } from "./prompt.js";

// crates/run/src/linux.rs has the same two.
const BOOTARGS = "console=ttyS0 earlycon=sbi panic=-1";
const COUNTED_SLICE = 80_000;
const SLICE = 100_000;

const { values: o } = parseArgs({
  options: {
    ram: { type: "string", default: "256" },
    "max-steps": { type: "string", default: "Infinity" },
    counted: { type: "boolean", default: false },
    type: { type: "string" },
    append: { type: "string", default: "" },
    dir: { type: "string", default: "target/linux" },
    disk: { type: "string", multiple: true },
    "no-disks": { type: "boolean", default: false },
    ahead: { type: "boolean", default: false },
  },
});
const wasm = new URL("../target/wasm32-unknown-unknown/release/jarvis_wasm.wasm", import.meta.url);
const [module, firmware, kernel, initrd, profile] = await Promise.all([
  readFile(wasm).then((b) => WebAssembly.compile(b)),
  ...["fw_dynamic.bin", "Image", "rootfs.cpio"].map((f) => readFile(`${o.dir}/${f}`)),
  readFile(`${o.dir}/profile`).catch(() => undefined),
]);
const now = o.counted ? "" : ` now=${Date.now() / 1000}`; // for linux/init
const args = `${BOOTARGS}${now} ${o.append}`.trim();
const disks = fileDisks(o.disk, o["no-disks"] ? undefined : o.dir);
const j = await Jarvis.createLinux(module, { firmware, kernel, initrd, profile, args, ramMiB: Number(o.ram), disks, ...(o.counted && { seed: new Uint8Array(32) }) });

if (o.ahead) {
  for (let r; (r = j.nextAhead()); ) {
    j.readAhead(disks[r.disk].readNow(r.offset, r.length));
    while (j.compileAhead(128));
  }
  console.log(`jarvis: compiled ${j.functionsAhead} functions ahead`);
}

// Lines to type, each once the output ends in a shell prompt.
const lines = o.type === undefined ? undefined : (await readFile(o.type, "utf8")).split("\n");
if (lines?.at(-1) === "") lines.pop();
let tail = "";

let why;
let wake = () => {};
if (!lines) {
  if (process.stdin.isTTY) process.stdin.setRawMode(true);
  process.stdin.on("data", (k) => {
    if (process.stdin.isTTY && k.includes(0x1d)) why = "stopped from the keyboard";
    else j.writeConsole(k);
    wake();
  });
}
const sleep = (ms) =>
  new Promise((done) => {
    const t = ms > 0 ? setTimeout(done, ms) : setImmediate(done);
    wake = () => {
      clearTimeout(t);
      done();
    };
  });

const start = performance.now();
let steps = 0;
let busy = 0;
while (!why) {
  const t = performance.now();
  const slice = o.counted ? COUNTED_SLICE : SLICE;
  const ran = o.counted ? j.runCounted(slice) : j.run(slice);
  steps += ran;
  busy += performance.now() - t;
  let served = false;
  for (let r; (r = j.nextDiskRequest()); served = true) j.completeDisk(r, disks[r.disk].readNow(r.offset, r.length));
  const out = j.readConsole();
  if (out.length) process.stdout.write(out);
  if (j.exitCode !== undefined) {
    why = j.exitCode === 0 ? "powered off" : `stopped with code ${j.exitCode}`;
    break;
  }
  if (steps >= Number(o["max-steps"])) why = "still running";
  if (lines) {
    tail = (tail + Buffer.from(out).toString("latin1")).slice(-16);
    if (PROMPT.test(tail) && lines.length) {
      tail = "";
      j.writeConsole(new TextEncoder().encode(lines.shift() + "\r"));
    }
  }
  if (!o.counted) j.setTime(Math.floor((performance.now() - start) * 10_000));
  // Idle: sleep until the next timer or a key.
  if (served) continue;
  if (ran < slice && !o.counted) await sleep(Math.min(j.idleTicks / 10_000, 100));
  else if (ran < slice && !lines) await sleep(100);
  // Let keys in now and then, while the guest is busy.
  else if (!lines && steps % 1_000_000 < slice) await sleep(0);
}
if (!lines) {
  if (process.stdin.isTTY) process.stdin.setRawMode(false);
  process.stdin.pause();
}
const secs = (performance.now() - start) / 1000;
console.log(
  `\njarvis: ${why} after ${steps} steps in ${secs.toFixed(2)}s, ` +
    `${(steps / busy / 1000).toFixed(0)} million/s while running; ` +
    `RAM hash ${j.ramHash.toString(16).padStart(16, "0")}`,
);
process.exitCode = j.exitCode === 0 ? 0 : 1;
