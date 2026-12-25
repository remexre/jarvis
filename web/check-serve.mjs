// Checks whom web/serve.mjs lets at a mount, and its end of the WebSocket:
//   node web/check-serve.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:http";
import { tmpdir } from "node:os";

const dir = mkdtempSync(`${tmpdir()}/jarvis-serve-`);
writeFileSync(`${dir}/file`, "contents");
const server = spawn(process.execPath, [new URL("serve.mjs", import.meta.url).pathname, "--port", "0", "--mount", `${dir}:/x`, "--mount", `${dir}:/y:ro`], {
  stdio: ["ignore", "pipe", "ignore"],
});
let failed = 0;
const ok = (got, want, what) => {
  const same = JSON.stringify(got) === JSON.stringify(want);
  if (!same) failed++;
  console.log(same ? `ok   ${what}` : `FAIL ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
};
try {
  const port = Number(/:(\d+)/.exec(await new Promise((f) => server.stdout.once("data", (d) => f(String(d)))))[1]);
  const base = `http://localhost:${port}`;

  /** The status of an attempt to open a mount. */
  const attempt = (path, headers) =>
    new Promise((done, fail) => {
      const r = request({ port, host: "127.0.0.1", path, headers: {
        Connection: "Upgrade", Upgrade: "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "AAAAAAAAAAAAAAAAAAAAAA==", ...headers } });
      r.on("upgrade", (res, socket) => (socket.destroy(), done(res.statusCode)));
      r.on("response", (res) => (res.resume(), done(res.statusCode)));
      r.on("error", fail);
      r.end();
    });
  const Host = `localhost:${port}`;
  ok(await attempt("/mounts/0", { Host, Origin: base }), 101, "the page itself");
  ok(await attempt("/mounts/0", { Host: `127.0.0.1:${port}`, Origin: `http://127.0.0.1:${port}` }), 101, "by its number");
  ok(await attempt("/mounts/0", { Host, Origin: "https://example.com" }), 403, "a page of another site");
  ok(await attempt("/mounts/0", { Host, Origin: "http://localhost:1" }), 403, "a page of another server here");
  ok(await attempt("/mounts/0", { Host, Origin: "null" }), 403, "a sandboxed frame, or a file");
  ok(await attempt("/mounts/0", { Host }), 403, "no page at all");
  ok(await attempt("/mounts/0", { Host: `example.com:${port}`, Origin: `http://example.com:${port}` }), 403, "a name that was made to lead here");
  ok(await attempt("/mounts/0", { Host: `localhost.example.com`, Origin: `http://localhost.example.com` }), 403, "a name like ours");
  ok(await attempt("/mounts/2", { Host, Origin: base }), 404, "a mount that is not there");
  ok(await attempt("/", { Host, Origin: base }), 404, "something else");
  ok(await (await fetch(`${base}/mounts.json`)).json(), [{ tag: "/x", path: "/mounts/0" }, { tag: "/y:ro", path: "/mounts/1" }], "the list");
  ok((await fetch(`${base}/mounts/0`)).status, 404, "a mount without a WebSocket");

  // Messages of every size of frame, both ways, by a client that is not ours.
  const socket = new WebSocket(`ws://localhost:${port}/mounts/0`, { headers: { Origin: base } });
  socket.binaryType = "arraybuffer";
  await new Promise((f, g) => ((socket.onopen = f), (socket.onerror = () => g(new Error("no connection")))));
  const answers = [];
  let wake;
  socket.onmessage = (e) => (answers.push(Buffer.from(e.data)), wake?.());
  const ask = async (kind, ...parts) => {
    const body = Buffer.concat(parts);
    const m = Buffer.alloc(7 + body.length);
    m.writeUInt32LE(m.length);
    m[4] = kind;
    body.copy(m, 7);
    socket.send(m);
    while (!answers.length) await new Promise((f) => (wake = f));
    const a = answers.shift();
    return a[4] === 7 ? `error ${a.readUInt32LE(7)}` : a.subarray(7);
  };
  const u32 = (n) => Buffer.from(new Uint32Array([n]).buffer);
  const str = (s) => Buffer.concat([Buffer.from([s.length, 0]), Buffer.from(s)]);
  const u64 = (n) => Buffer.concat([u32(n), u32(0)]);
  await ask(100, u32(1 << 20), str("9P2000.L"));
  await ask(104, u32(0), u32(~0), str(""), str(""), u32(0));
  await ask(110, u32(0), u32(1), Buffer.from([1, 0]), str("file"));
  await ask(12, u32(1), u32(2));
  for (const n of [1, 100, 126, 5000, 65510, 65536, 500000]) {
    const data = Buffer.from(Array.from({ length: n }, (_, i) => (i * 7 + n) >> 3));
    const put = await ask(118, u32(1), u64(0), u32(n), data);
    const back = await ask(116, u32(1), u64(0), u32(n));
    ok([put.readUInt32LE?.(0), back.subarray?.(4).equals(data)], [n, true], `${n} bytes there and back`);
  }
  socket.close();
} finally {
  server.kill();
  rmSync(dir, { recursive: true });
}
console.log(`check-serve: ${failed} failed`);
process.exitCode = failed ? 1 : 0;
