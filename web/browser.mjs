// Boots the page in a real Firefox and types at it, by WebDriver:
//   node web/browser.mjs FILE [--dir target/cheri] [--path /?QUERY] [--shot PNG]
//                        [--timeout SECONDS] [--mount DIR[:/PATH][:ro]]...
// types the lines of FILE, one at each shell prompt, and prints the console. A line
// like ^C is pressed half a second after the one before it, prompt or not. The
// expression in a line like "js: 1 + 1" is evaluated in the page and printed, at the
// prompt, and with "now:" also half a second after the line before.
// Needs geckodriver on PATH, and Firefox where it looks for it, or in $FIREFOX.
import { spawn } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { parseArgs } from "node:util";

const { values: o, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    dir: { type: "string", default: "target/cheri" },
    path: { type: "string", default: "/" },
    shot: { type: "string" },
    mount: { type: "string", multiple: true, default: [] },
    timeout: { type: "string", default: "60" },
  },
});
const lines = positionals[0] ? (await readFile(positionals[0], "utf8")).split("\n").filter(Boolean) : [];

const kids = [];
/** Starts a program and waits for a line of its output that matches. */
function start(cmd, args, want) {
  const p = spawn(cmd, args, { stdio: ["ignore", "pipe", "inherit"] });
  kids.push(p);
  return new Promise((done, fail) => {
    let out = "";
    p.on("error", fail);
    p.on("exit", (c) => fail(new Error(`${cmd} ended with ${c}`)));
    p.stdout.on("data", (d) => {
      out += d;
      const m = want.exec(out);
      if (m) done(m);
    });
  });
}
const port = 20000 + (process.pid % 20000);
let session;
async function wd(method, path, body) {
  const r = await fetch(`http://127.0.0.1:${port}${path}`, { method, headers: { "Content-Type": "application/json" }, body: body && JSON.stringify(body) });
  const { value } = await r.json();
  if (value?.error) throw new Error(`${value.error}: ${value.message}`);
  return value;
}
const js = (script, ...args) => wd("POST", `${session}/execute/sync`, { script, args });
async function type(text) {
  const el = await wd("POST", `${session}/element`, { using: "css selector", value: "#screen" });
  await wd("POST", `${session}/element/${Object.values(el)[0]}/value`, { text });
}

let failed = false;
try {
  const server = new URL("serve.mjs", import.meta.url).pathname;
  const [, url] = await start("node", [server, "--port", "0", "--dir", o.dir, ...o.mount.flatMap((m) => ["--mount", m])], /(http:\S+)/);
  kids.push(spawn("geckodriver", ["--port", String(port), "--log", "fatal"], { stdio: ["ignore", "ignore", "inherit"] }));
  for (let i = 0; !(await wd("GET", "/status").catch(() => false)); i++) {
    if (i === 100) throw new Error("geckodriver does not answer. Is it on PATH?");
    await new Promise((r) => setTimeout(r, 100));
  }
  const options = { args: ["-headless"], ...(process.env.FIREFOX && { binary: process.env.FIREFOX }) };
  const s = await wd("POST", "/session", { capabilities: { alwaysMatch: { browserName: "firefox", "moz:firefoxOptions": options } } });
  session = `/session/${s.sessionId}`;
  const t0 = performance.now();
  await wd("POST", `${session}/url`, { url: new URL(o.path, url.replace("localhost", "127.0.0.1")).href });
  const end = Date.now() + 1000 * Number(o.timeout);
  let at = 0; // how much of the console has been seen
  let ready;
  for (;;) {
    const [text, status] = await js("return [globalThis.term?.log ?? '', document.getElementById('status').textContent]");
    process.stdout.write(text.slice(at));
    const fresh = at < text.length;
    at = text.length;
    if (/stopped|Error/.test(status)) {
      console.log(`\n${s.capabilities.browserName} ${s.capabilities.browserVersion}: ${status}`);
      failed = !status.includes("stopped with code 0");
      break;
    }
    if (Date.now() > end) throw new Error(`timed out; the page says: ${status}`);
    const evaluate = async () => console.log(`\npage: ${await js(`return String(${lines.shift().replace(/^\w+:/, "")})`)}`);
    if (ready && /^(\^[A-Z]$|now:)/.test(lines[0])) {
      await new Promise((r) => setTimeout(r, 500));
      if (lines[0][0] === "^") await type(`\uE009${lines.shift()[1].toLowerCase()}\uE000`);
      else await evaluate();
    } else if (/# (\x1b\[6n)?$/.test(text) && (fresh || !ready)) {
      ready ??= performance.now() - t0;
      while (lines[0]?.startsWith("js:")) await evaluate();
      if (o.shot && !lines.length) await writeFile(o.shot, Buffer.from(await wd("GET", `${session}/screenshot`), "base64"));
      if (!lines.length) {
        await js("machine.type(new TextEncoder().encode('exit\\r'))");
        continue;
      }
      // Real key events, so that the terminal is tested too.
      await type(`${lines.shift()}\uE007`);
    } else await new Promise((r) => setTimeout(r, 30));
  }
  console.log(`first prompt ${(ready / 1000).toFixed(1)}s after opening the page`);
} catch (e) {
  console.error(String(e));
  failed = true;
} finally {
  if (session) await wd("DELETE", session).catch(() => {});
  for (const k of kids) k.kill();
}
process.exitCode = failed ? 1 : 0;
process.exit();
