// Boots target/cheri under Node with JavaScript processes, which run in worker
// threads, and the terminal as its console:
//   node web/run-js.js [--ram MIB] [--type FILE] [--append ARGS] [--dir DIR]
//                       [--disk FILE] [--no-disks] [--mount DIR[:/PATH][:ro]]...
//                       [--home DIR] [--page MODULE]
// --home keeps files as the page does, in three files in DIR.
// --type types the lines of FILE, one at each shell prompt. Ctrl-] stops it.
// --page plays the page: the module's offer(machine) can call machine.expose().
import { readFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { fileDisks } from "./jarvis/file-disks.js";
import { directMounts, orUsage } from "./jarvis/file-server.js";
import { Machine } from "./jarvis/host.js";
import { storeMount } from "./jarvis/file-store.js";
import { PROMPT } from "./prompt.js";

const { values: o } = parseArgs({
  options: {
    ram: { type: "string", default: "256" },
    type: { type: "string" },
    append: { type: "string", default: "" },
    dir: { type: "string", default: "target/cheri" },
    disk: { type: "string", multiple: true },
    "no-disks": { type: "boolean", default: false },
    page: { type: "string" },
    mount: { type: "string", multiple: true },
    home: { type: "string" },
  },
});
const wasm = new URL("../target/wasm32-unknown-unknown/release/jarvis_wasm.wasm", import.meta.url);
const [module, firmware, kernel, initrd, profile] = await Promise.all([
  readFile(wasm).then((b) => WebAssembly.compile(b)),
  ...["fw_dynamic.bin", "Image", "rootfs.cpio"].map((f) => readFile(`${o.dir}/${f}`)),
  readFile(`${o.dir}/profile`).catch(() => undefined),
]);
const lines = o.type === undefined ? undefined : (await readFile(o.type, "utf8")).split("\n").filter(Boolean);
const raw = !lines && process.stdin.isTTY;

let tail = "";
let started = 0;
const size = () => ({ cols: process.stdout.columns ?? 80, rows: process.stdout.rows ?? 24 });
const machine = new Machine({
  wasm: module,
  images: { firmware, kernel, initrd, profile },
  disks: fileDisks(o.disk, o["no-disks"] ? undefined : o.dir),
  mounts: [...orUsage(() => directMounts(o.mount)), ...(o.home ? [storeMount(o.home)] : [])],
  args: o.append,
  ramMiB: Number(o.ram),
  size: size(),
  onSpawn: () => started++,
  onConsole(data) {
    process.stdout.write(data);
    if (!lines) return;
    tail = (tail + Buffer.from(data).toString("latin1")).slice(-16);
    if (PROMPT.test(tail)) {
      tail = "";
      machine.type(new TextEncoder().encode(`${lines.shift() ?? "exit"}\r`));
    }
  },
  onStop({ code, error, steps, ms, busy }) {
    if (raw) process.stdin.setRawMode(false);
    const how = error ?? (code === undefined ? "stopped from the keyboard" : `stopped with code ${code}`);
    console.log(`\njarvis: ${how}`);
    if (steps)
      console.log(`${steps} steps in ${(ms / 1000).toFixed(2)}s, ${(steps / busy / 1000).toFixed(0)} million/s while running; ` +
        `${started} JavaScript processes`);
    process.exit(code === 0 ? 0 : 1);
  },
});
if (o.page) (await import(pathToFileURL(o.page))).offer(machine);
if (!lines) {
  if (raw) process.stdin.setRawMode(true);
  process.stdout.on("resize", () => machine.resize(size()));
  process.stdin.on("data", (k) => (raw && k.includes(0x1d) ? machine.stop() : machine.type(k)));
}
