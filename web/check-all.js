// Opens all pages of `nix run .#all` in a real browser, as somebody at another computer would who
// comes to them by https and nginx:
//   node web/check-all.js PROGRAM [--shots DIR]
// where PROGRAM serves them. Needs nginx and openssl on PATH, and what web/webdriver.js does.
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { parseArgs } from "node:util";
import { results, sleep } from "./check-page.js";
import { PROMPT } from "./prompt.js";
import { Browser, KEY, endAll, start } from "./webdriver.js";

const { values: { shots }, positionals: [program] } = parseArgs({ allowPositionals: true, options: { shots: { type: "string" } } });
const { ok, count } = results();
const dir = mkdtempSync(`${tmpdir()}/jarvis-all-`);
const port = 40000 + (process.pid % 20000);
const site = `https://jarvis.test:${port}/`;

const [, behind] = await start(program, ["--port", "0"], /(http:\S+)/);
execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", `${dir}/key.pem`, "-out", `${dir}/cert.pem`,
  "-days", "2", "-subj", "/CN=jarvis.test", "-addext", "subjectAltName=DNS:jarvis.test"], { stdio: "ignore" });
// The server block is that of docs/static-hosting.md. The rest is what a system's own file has.
writeFileSync(`${dir}/nginx.conf`, `
daemon off;
pid pid;
error_log stderr;
events {}
http {
  log_format check '$status $body_bytes_sent $request_uri';
  access_log log check;
  client_body_temp_path body; proxy_temp_path proxy; fastcgi_temp_path fastcgi; uwsgi_temp_path uwsgi; scgi_temp_path scgi;
  server {
    listen 127.0.0.1:${port} ssl;
    http2 on;
    server_name jarvis.test;
    ssl_certificate cert.pem;
    ssl_certificate_key key.pem;
    location / {
      proxy_pass ${behind};
    }
  }
}`);
const nginx = spawn("nginx", ["-e", "stderr", "-p", `${dir}/`, "-c", "nginx.conf"], { stdio: "inherit" });
const requests = () => readFileSync(`${dir}/log`, "utf8").trim().split("\n").map((l) => l.split(" ")).map(([status, bytes, path]) => ({ status, bytes: Number(bytes), path }));

const b = await Browser.launch({
  prefs: { "network.dns.localDomains": "jarvis.test" },
  args: ["--host-resolver-rules=MAP jarvis.test 127.0.0.1"],
  anyCertificate: true,
});
const text = (selector) => b.js("return document.querySelector(arguments[0])?.textContent ?? ''", selector).catch(() => "");
/** Waits until something is so. The limit is only for what never comes. */
async function until(what, get) {
  for (const end = Date.now() + 600_000; !(await get()); await sleep(30))
    if (Date.now() > end) throw new Error(`waited too long for ${what}. The page says: ${await text("#status")}`);
}
const type = (line) => b.js("machine.type(arguments[0] + '\\r')", line);
const prompts = () => b.js("return [...document.querySelectorAll('.pane')].map((p) => p.terminal?.log ?? '')");

/** How to see that each page works. One that is not here has to be added. */
const pages = {
  async terminal(want) {
    await until("the machine", async () => /^(running|Error)/.test(await text("#status")));
    const run = (command) => b.js("return machine.exec(arguments[0]).then((r) => r.stdout.trim())", command);
    ok([await text("#status"), await run("cat ~/kept"), await run("cc --version | grep -o 'clang version'")], [...want, "clang version"], "a machine with a compiler");
    await type("echo 'from before' >~/kept; sync; touch /tmp/typed");
    await until("the shell", () => run("ls /tmp/typed"));
  },
  async demo() {
    await until("the machine", async () => /^Running/.test(await text("#status")));
    await type("echo 'From the shell' >/page/title");
    await until("the page to change", async () => (await text("h1")) === "From the shell");
  },
  async env() {
    await until("the players", async () => /^(done|Error)/.test(await text("#status")));
    ok([await text("#status"), (await text("#log")).match(/^reward: .*/gm)], ["done: set from the guest", ["reward: 1", "reward: 0.6", "reward: 0", "reward: 0"]], "each player gets its reward");
  },
  async playground() {
    await until("the button", () => b.js("return document.querySelector('button').disabled === false").catch(() => false));
    await b.click("document.querySelector('button')");
    await until("the program", async () => /^SIGSEGV at line 8\n/.test(await text("#status")));
  },
  async terminals() {
    await until("two shells", async () => (await prompts().catch(() => [])).filter((p) => PROMPT.test(p)).length === 2);
  },
};

try {
  await until("nginx", () => fetch(behind).then(() => requests()).catch(() => false));
  await b.open(site);
  const names = await b.js("return [...document.querySelectorAll('li a')].map((a) => a.getAttribute('href').replace('.html', ''))");
  ok(names.filter((n) => !pages[n]), [], "web/check-all.js knows how to try every page");
  ok(Object.keys(pages).filter((n) => !names.includes(n)), [], "and all of them are there");
  ok([await b.js("return crossOriginIsolated"), await b.js("return document.getElementById('problem').hidden")], [true, true], "the first page finds nothing wrong");
  if (shots) await b.screenshot(`${shots}/all.png`);

  // They stay open, so in the end there are machines in all of them at once.
  const tabs = {};
  let seen = 0;
  for (const name of names.filter((n) => pages[n])) {
    tabs[name] = await b.tab();
    await b.open(site);
    // Terminals keep what they show only if asked to.
    await b.js("for (const a of document.links) a.search = '?log'");
    await b.click(`[...document.links].find((a) => a.pathname === "/${name}.html")`);
    await pages[name](["running", ""]);
    const all = requests();
    ok(true, true, `${name} works, for ${(all.slice(seen).reduce((n, r) => n + r.bytes, 0) / 1e6).toFixed(1)} MB more`);
    seen = all.length;
    if (shots) await b.screenshot(`${shots}/${name}.png`);
  }

  // Two of the only page that keeps files.
  await b.tab();
  await b.open(`${site}terminal.html`);
  await pages.terminal(["running, but files in /home will not be kept: another tab has them open", ""]);
  await b.tab("close");
  await b.tab(tabs.terminal);
  await b.open(site);
  await b.click("document.querySelector('a[href=\"terminal.html\"]')");
  await pages.terminal(["running", "from before"]);

  // 499 is nginx's for an answer that the browser no longer wanted, as when a page goes.
  const all = requests().filter((r) => r.path !== "/favicon.ico" && r.status !== "499");
  ok(all.filter((r) => Number(r.status) >= 400), [], "nothing was missing");
  const times = Map.groupBy(all.filter((r) => r.status === "200"), (r) => r.path);
  ok([...times].filter(([, r]) => r.length > 1).map(([path]) => path), [], "and nothing was downloaded twice");

  await b.open(`http://jarvis.test:${new URL(behind).port}/`);
  ok(await text("#problem"), "These pages need shared memory, which browsers only give to a page that comes over https.", "plain http from another computer says so");
} catch (e) {
  console.log(`FAIL ${e.message}`);
  count.failed++;
}
await b.close();
endAll();
await new Promise((f) => (nginx.on("exit", f), nginx.kill()));
rmSync(dir, { recursive: true });
console.log(`all: ${count.failed} failed`);
process.exit(count.failed ? 1 : 0);
