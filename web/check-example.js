// Opens the page of examples/env in a real browser, from a web server that knows nothing of it:
//   node web/check-example.js SITE
import { guest, results } from "./check-page.js";
import { serveStatic } from "./static-server.js";
import { Browser, endAll } from "./webdriver.js";

const { ok, count } = results();
const b = await Browser.launch({});
const site = await serveStatic(process.argv[2]);
await b.open(site.url);
const status = () => b.js("return document.getElementById('status')?.textContent ?? ''").catch(() => "");
await guest(b).until("the page to be done", async () => /^(done|Error)/.test(await status()));
ok(await status(), "done: set from the guest", "the example's page");
ok(site.requests.filter((r) => r.status !== 200).map((r) => r.path), [], "nothing was missing");
await b.close();
endAll();
console.log(`example: ${count.failed} failed`);
process.exit(count.failed ? 1 : 0);
