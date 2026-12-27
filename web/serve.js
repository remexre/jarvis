// Serves the page to this computer only:
//   node web/serve.js [--port 8000] [--dir target/cheri] [--terminal target/terminal]
//                      [--mount DIR[:/PATH][:ro]]...
// with the two headers that let a page use shared memory. The guest gets each DIR of
// this computer, at PATH or /mnt, to read and write or only to read.
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { readdir, readFile } from "node:fs/promises";
import { parseArgs } from "node:util";
import { connect, orUsage, parseMounts } from "./jarvis/file-server.js";
import { accept } from "./websocket.js";

const { values: o } = parseArgs({
  options: {
    port: { type: "string", default: "8000" },
    dir: { type: "string", default: "target/cheri" },
    terminal: { type: "string", default: "target/terminal" },
    mount: { type: "string", multiple: true, default: [] },
  },
});
const here = (f) => new URL(f, import.meta.url);
const files = new Map([["/", [here("index.html"), "text/html"]]]);
for (const dir of ["", "jarvis/"])
  for (const f of await readdir(here(`./${dir}`)))
    if (/\.(js|html)$/.test(f)) files.set(`/${dir}${f}`, [here(dir + f), f.endsWith("html") ? "text/html" : "text/javascript"]);
for (const f of ["fw_dynamic.bin", "Image", "rootfs.cpio", "profile"]) files.set(`/images/${f}`, [`${o.dir}/${f}`, "application/octet-stream"]);
files.set("/jarvis/jarvis_wasm.wasm", [here("../target/wasm32-unknown-unknown/release/jarvis_wasm.wasm"), "application/wasm"]);

const TERMINAL_TYPES = { js: "text/javascript", css: "text/css", wasm: "application/wasm", woff2: "font/woff2" };

const mounts = orUsage(() => parseMounts(o.mount));

const server = createServer(async (req, res) => {
  const { pathname } = new URL(req.url, "http://localhost");
  // Pieces of disks, from scripts/split-disks.mjs, are named by their contents.
  const [, piece] = /^\/images\/disks\/([0-9a-f]+\.gz|index\.json)$/.exec(pathname) ?? [];
  // From scripts/build-terminal.sh.
  const [, name, ext] = /^\/jarvis\/terminal\/([\w-]+\.(\w+))$/.exec(pathname) ?? [];
  const [path, type] = piece ? [`${o.dir}/disks/${piece}`, "application/octet-stream"]
    : name ? [`${o.terminal}/${name}`, TERMINAL_TYPES[ext] ?? "text/plain"]
    : (files.get(pathname) ?? []);
  const body = pathname === "/mounts.json" ? JSON.stringify(mounts.map(({ tag }, i) => ({ tag, path: `/mounts/${i}` })))
    : path && (await readFile(path).catch(() => undefined));
  res.writeHead(body ? 200 : 404, {
    "Content-Type": (body && type) || "text/plain",
    "Cross-Origin-Opener-Policy": "same-origin",
    "Cross-Origin-Embedder-Policy": "require-corp",
    "Cache-Control": body && piece?.endsWith(".gz") ? "max-age=31536000, immutable" : "no-cache",
  });
  res.end(body ?? "not found");
});

// A mount is a WebSocket. Any page in the browser can try to open one, and so can any
// program on this computer, so look at who asks. Pages of other sites have another
// Origin. One whose name was made to lead here has another Host. And other users of
// this computer could write as us.
server.on("upgrade", (req, socket, head) => {
  const mount = mounts[/^\/mounts\/(\d+)$/.exec(req.url)?.[1]];
  const { host = "", origin } = req.headers;
  const local = /^(localhost|127\.0\.0\.1)(:\d+)?$/.test(host);
  const why = !mount ? "404 Not Found"
    : !local || origin !== `http://${host}` || !sameUser(socket) ? "403 Forbidden"
    : undefined;
  if (why) {
    if (mount) console.error(`refused ${mount.tag} to a connection from ${origin ?? "no page"}, to ${host}`);
    return socket.end(`HTTP/1.1 ${why}\r\nConnection: close\r\n\r\n`);
  }
  const files = connect(mount, { onMessage: (m) => client.send(m), onClose: () => client.close() });
  const client = accept(req, socket, head, { onMessage: files.send, onClose: files.close });
});

/** Whether the program at the other end of a connection from here is run by us. */
function sameUser(socket) {
  const port = (n) => n.toString(16).toUpperCase().padStart(4, "0");
  const ends = [`0100007F:${port(socket.remotePort)}`, `0100007F:${port(socket.localPort)}`];
  return ["tcp", "tcp6"].filter((f) => existsSync(`/proc/net/${f}`)).some((f) => {
    const rows = readFileSync(`/proc/net/${f}`, "latin1").split("\n").map((l) => l.trim().split(/\s+/));
    // Number, their end, ours, state (1 is open), queues, timer, retries, user.
    const row = rows.find((r) => r[3] === "01" && r[1].endsWith(ends[0]) && r[2].endsWith(ends[1]));
    return row !== undefined && Number(row[7]) === process.getuid();
  });
}

server.listen(Number(o.port), "127.0.0.1", () => console.log(`http://localhost:${server.address().port}/`));
