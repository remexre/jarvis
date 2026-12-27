// Boots the page of scripts/build-static.mjs in a real browser from web servers that know
// nothing of it, with and without the headers for shared memory, and looks at what the
// page says where it cannot work:
//   node web/check-static.js [--site target/static] [--part NAME]
// Without a name, it runs all parts at once, each in a browser of its own.
// web/webdriver.js says what it needs.
import { spawn } from "node:child_process";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { guest, results, sleep } from "./check-page.js";
import { serveStatic } from "./static-server.js";
import { Browser, endAll } from "./webdriver.js";

const { values: o } = parseArgs({ options: { site: { type: "string", default: "target/static" }, part: { type: "string" } } });
const { ok, count } = results();
const servers = [];
const serve = async (options) => {
  const s = await serveStatic(o.site, options);
  servers.push(s);
  return s;
};
const firefox = !process.env.CHROMIUM;
let b;
const workers = () => b.js("return navigator.serviceWorker.getRegistrations().then((all) => all.map((r) => r.active?.scriptURL))");
const statusNow = () => b.js("return document.getElementById('status')?.textContent").catch(() => undefined); // it may be loading again
/** Opens a page that is not going to run, and checks what it says about that. */
async function has(url, want, what) {
  await b.open(url);
  let got;
  for (const end = Date.now() + 120_000; Date.now() < end && !want.test(got); await sleep(50)) got = await statusNow();
  ok(want.test(got) || got, true, what);
}
/** Uses the machine: a disk, a JavaScript process and /home. Without a URL, in the page that is open. */
async function use(url, { kept, status = "running" } = {}) {
  const { until, prompt, sh, log } = guest(b);
  const t0 = performance.now();
  if (url) await b.open(url);
  await until("the machine", async () => /^(running|Error|jarvis)/i.test(await statusNow()));
  const got = await statusNow();
  if (!/^running/i.test(got)) return ok(got, status, "the machine runs");
  await prompt();
  const seconds = ((performance.now() - t0) / 1000).toFixed(1);
  ok([got, await b.js("return crossOriginIsolated")], [status, true], `it boots, to a prompt after ${seconds}s`);
  ok(/bash/.test(await sh("echo $BASH_VERSION bash; sort --version | head -1")) && /GNU coreutils/.test(await log()), true, "programs come from the disks");
  ok(await sh("js -e 'console.log(sys.readAll(sys.open(\"/proc/version\")).length > 9, sys.getppid() > 0)'"), "true true", "JavaScript processes run");
  if (kept) ok(await sh("cat ~/kept"), kept, "/home is as it was");
  await sh("echo 'from the last visit' >~/kept; sync");
}
/** Whether every request found something and none was for a part of a file. */
const clean = (s, what) => ok(s.requests.filter((r) => r.path !== "/favicon.ico" && (r.status !== 200 || r.range)).map((r) => r.path), [], what);
const loads = (s, path) => s.requests.filter((r) => r.path === path).length;

const HTML = (script, before = "") => `<!doctype html><title>x</title>${before}<div id="status">loading</div><div id="screen" style="height: 20em"></div>
<script type="module">
  import { boot, isolate } from "./jarvis/jarvis/index.js";
  import { Terminal } from "./jarvis/jarvis/term.js";
  const say = (s) => (document.getElementById("status").textContent = s);
  try {
    ${script}
    const term = await Terminal.create(document.getElementById("screen"), { log: true });
    const machine = await boot({ images: "jarvis/images", terminal: term });
    Object.assign(globalThis, { term, machine });
    say("running");
  } catch (e) { say(e.message); }
</script>`;

const parts = {
  async headers() {
    const s = await serve({ headers: "all" });
    await use(`${s.url}?log`);
    ok(await workers(), [], "without a service worker");
    clean(s, "nothing was missing, and nobody asked for a part of a file");
  },

  // In a subdirectory, with a page for everything, and .gz files that arrive unpacked.
  async worker({ kept, status } = { kept: "from the last visit" }) {
    const s = await serve({ at: "/foo/bar/", missing: "index", unpack: true });
    await use(`${s.url}?log`, { status });
    ok(await workers(), [`${s.url}isolate-worker.js`], "by a service worker");
    ok(loads(s, "/foo/bar/"), 2, "the page loaded twice");
    ok(loads(s, "/foo/bar/images/Image"), 1, "and the images once");
    await b.open("about:blank");
    await use(`${s.url}?log`, { kept, status });
    ok(await b.js("return performance.getEntriesByType('navigation')[0].type"), "navigate", "the next visit does not load it again");
    // Past all caches and the service worker. Only Firefox lets a page ask for that.
    const before = loads(s, "/foo/bar/");
    await b.js("document.body.id = 'old'; location.reload(true)").catch(() => {});
    while (await b.js("return document.body?.id !== ''").catch(() => true)) await sleep(20);
    await use(undefined, { kept, status });
    if (firefox) ok(loads(s, "/foo/bar/") - before, 2, "a reload past the service worker, and another to have it back");
    if (firefox) clean(s, "nobody asked for a part of a file");
    s.gone.add("/foo/bar/isolate-worker.js");
    await b.open(`${s.url}mounts.json`);
    await guest(b).until("the service worker to leave", async () => !(await workers()).length);
    ok(true, true, "the service worker leaves when it is gone from the server");
  },

  // The second time that someone comes who has used the compiler, it is compiled and read early.
  async ahead() {
    const s = await serve({ headers: "all" });
    const { prompt, sh } = guest(b);
    const pieces = () => s.requests.filter((r) => r.path.endsWith(".gz")).length;
    const visit = async () => {
      await b.open(`${s.url}?log`);
      await prompt();
      const before = pieces();
      const functions = await b.js("return Promise.race([machine.compiled, new Promise((f) => setTimeout(f, 900000, 'too slow'))])");
      return { functions, fetched: pieces() - before, args: /ahead=\S*/.exec(await sh("cat /proc/cmdline"))?.[0] };
    };
    const cc = () => sh("echo 'int main() { return 7; }' >/tmp/a.c && cc /tmp/a.c -o /tmp/a && /tmp/a; echo $?");
    const first = await visit();
    ok([first.fetched, first.functions < 1000, first.args], [0, true, undefined], `at first there is little to compile ahead (${first.functions} functions), and nothing is fetched for it`);
    ok(await cc(), "7", "the compiler works");
    const second = await visit();
    ok([second.fetched, second.functions > 2000, /[=,]dev\b/.test(second.args)], [0, true, true], `then the compiler is (${second.functions} functions), and nothing is fetched either`);
    const cached = Number(await sh("awk '/^Cached/ { print $2 }' /proc/meminfo"));
    ok(cached > 40_000, true, `the guest has read it (${cached} kB)`);
    ok(await cc(), "7", "it works");
    await b.open(`${s.url}?log&ahead=none`);
    await prompt();
    ok(await sh("grep -c ahead= /proc/cmdline"), "0", "?ahead=none does without");
  },

  // Firefox keeps no files there, not even until the window is closed. Chromium does that.
  private: () => (firefox ? parts.worker({ status: "running, but files in /home will not be kept: this browser does not let pages keep files here. Some do not in private windows" }) : parts.worker()),

  async "no-workers"() {
    const s = await serve();
    await has(s.url, /has no service workers/, "the page says so");
    ok(loads(s, "/"), 1, "and does not load again");
  },

  // Hosts and pages where it cannot work.
  async cannot() {
    const inFrame = '<!doctype html><div id="status">loading</div><iframe src="/index.html" style="width: 90%; height: 20em"></iframe>' +
      '<script>setInterval(() => { status.textContent = document.querySelector("iframe").contentDocument.getElementById("status")?.textContent ?? "loading"; }, 50); var status = document.getElementById("status");</script>';
    const plain = await serve({ pages: { "/frame.html": inFrame.replaceAll("status.textContent", "box.textContent").replace("var status", "var box") } });
    await has(`${plain.url}frame.html`, /It is in a frame/, "a frame in a page without the headers says so");
    ok(await workers(), [], "and has no service worker");
    const half = await serve({ headers: "pages" });
    await has(half.url, /machine\.js did not load.*Cross-Origin-Embedder-Policy/, "a host that sends the headers for pages only is told so");
    const s = await serve({ missing: 403 });
    await has(`http://jarvis.test:${new URL(s.url).port}/`, /has to come over https/, "plain http from another computer says so");
    await has(pathToFileURL(`${o.site}/index.html`).href, /They have to come from a web server/, "a page from a file says so");
  },

  // A page of one's own, above the site's directory.
  async own() {
    const at = "/blog/jarvis/";
    const isolating = (worker) => HTML(`await isolate({ worker: ${JSON.stringify(worker)} });`);
    const pages = {
      "/blog/plain.html": HTML(""),
      "/blog/below.html": isolating("jarvis/isolate-worker.js"),
      "/blog/absent.html": isolating("absent.js"),
      "/blog/good.html": isolating("sw.js"),
      "/blog/sw.js": 'importScripts("jarvis/jarvis/isolate-worker.js");',
      "/blog/theirs.js": "addEventListener('fetch', () => {});",
    };
    const s = await serve({ at, pages });
    const base = `${new URL(s.url).origin}/blog/`;
    await has(`${base}plain.html`, /call isolate\(\) first/, "boot() alone says what is missing");
    ok([await workers(), loads(s, "/blog/plain.html")], [[], 1], "and neither adds a service worker nor loads the page again");
    await has(`${base}below.html`, /can only help pages in \S+\/blog\/jarvis\//, "a service worker in the wrong place says so");
    await has(`${base}absent.html`, /absent\.js did not start/, "one that is not there says so");
    await b.js("return navigator.serviceWorker.register('theirs.js').then(() => navigator.serviceWorker.ready).then(() => {})");
    await has(`${base}good.html`, /a service worker of its own, \S+theirs\.js/, "one that the site has stays");
    ok(await workers(), [`${base}theirs.js`], "and nothing replaces it");
    await b.js("return navigator.serviceWorker.getRegistration().then((r) => r.unregister())");
    await use(`${base}good.html`);
    ok(await workers(), [`${base}sw.js`], "by a service worker beside the page");
  },
};

/** How to start the browser for a part. */
const LAUNCH = {
  cannot: firefox ? { prefs: { "network.dns.localDomains": "jarvis.test", "security.fileuri.strict_origin_policy": true /* as for people */ } } : { args: ["--host-resolver-rules=MAP jarvis.test 127.0.0.1"] },
  private: firefox ? { prefs: { "browser.privatebrowsing.autostart": true } } : { args: ["--incognito"] },
  "no-workers": { prefs: { "dom.serviceWorkers.enabled": false } },
};
if (!firefox) delete parts["no-workers"]; // it cannot turn them off

/** Runs a part as a program of its own, and prints what it says when it has ended. */
const start = (part) => new Promise((done) => {
  const p = spawn(process.execPath, [...process.argv.slice(1), "--part", part], { stdio: ["ignore", "pipe", "pipe"] });
  let out = "";
  for (const stream of [p.stdout, p.stderr]) stream.setEncoding("utf8").on("data", (s) => (out += s));
  p.on("exit", (code) => (console.log(`${part}\n${out.replace(/^/gm, "  ").trimEnd()}`), done(code)));
});

if (!o.part) {
  const failed = (await Promise.all(Object.keys(parts).map(start))).filter((code) => code !== 0).length;
  console.log(`check-static: ${failed} of ${Object.keys(parts).length} parts failed`);
  process.exit(failed ? 1 : 0);
}
let error;
try {
  b = await Browser.launch(LAUNCH[o.part] ?? {});
  console.log(b.name);
  await parts[o.part]();
} catch (e) {
  error = e;
  console.error(e);
}
for (const s of servers) s.close();
await b?.close();
endAll();
process.exit(count.failed || error ? 1 : 0);
