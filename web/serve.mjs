// Serves the page to this computer only:
//   node web/serve.mjs [--port 8000] [--dir target/cheri] [--terminal target/terminal]
// with the two headers that let a page use shared memory.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { parseArgs } from "node:util";

const { values: o } = parseArgs({
  options: {
    port: { type: "string", default: "8000" },
    dir: { type: "string", default: "target/cheri" },
    terminal: { type: "string", default: "target/terminal" },
  },
});
const here = (f) => new URL(f, import.meta.url);
const files = new Map([["/", [here("index.html"), "text/html"]]]);
for (const f of ["index.html", "disk.mjs", "host.mjs", "machine.mjs", "proc.mjs", "sys.mjs", "numbers.mjs", "protocol.mjs", "platform.mjs", "jarvis.mjs", "term.mjs"])
  files.set(`/${f}`, [here(f), f.endsWith("html") ? "text/html" : "text/javascript"]);
for (const f of ["fw_dynamic.bin", "Image", "rootfs.cpio"]) files.set(`/images/${f}`, [`${o.dir}/${f}`, "application/octet-stream"]);
files.set("/images/jarvis_wasm.wasm", [here("../target/wasm32-unknown-unknown/release/jarvis_wasm.wasm"), "application/wasm"]);

const TERMINAL_TYPES = { js: "text/javascript", css: "text/css", wasm: "application/wasm", woff2: "font/woff2" };

const server = createServer(async (req, res) => {
  const { pathname } = new URL(req.url, "http://localhost");
  // Pieces of disks, from scripts/split-disks.mjs, are named by their contents.
  const [, piece] = /^\/images\/disks\/([0-9a-f]+\.gz|index\.json)$/.exec(pathname) ?? [];
  // From scripts/build-terminal.sh.
  const [, name, ext] = /^\/terminal\/([\w-]+\.(\w+))$/.exec(pathname) ?? [];
  const [path, type] = piece ? [`${o.dir}/disks/${piece}`, "application/octet-stream"]
    : name ? [`${o.terminal}/${name}`, TERMINAL_TYPES[ext] ?? "text/plain"]
    : (files.get(pathname) ?? []);
  const body = path && (await readFile(path).catch(() => undefined));
  res.writeHead(body ? 200 : 404, {
    "Content-Type": body ? type : "text/plain",
    "Cross-Origin-Opener-Policy": "same-origin",
    "Cross-Origin-Embedder-Policy": "require-corp",
    "Cache-Control": body && piece?.endsWith(".gz") ? "max-age=31536000, immutable" : "no-cache",
  });
  res.end(body ?? "not found");
});
server.listen(Number(o.port), "127.0.0.1", () => console.log(`http://localhost:${server.address().port}/`));
