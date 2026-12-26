// Tests in a real browser what web/files.mjs keeps:
//   node web/check-home.mjs [--dir target/cheri] [--seeds 5] [--shot PNG]
// web/webdriver.mjs says what it needs.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { parseArgs } from "node:util";
import { guest, results, sleep } from "./check-page.mjs";
import { Browser, endAll } from "./webdriver.mjs";

const { values: o } = parseArgs({ options: { dir: { type: "string", default: "target/cheri" }, seeds: { type: "string", default: "5" }, shot: { type: "string" } } });
const { ok, count } = results();
const LIMIT = 48 << 20;
// Firefox takes this in kB, as what all sites together may keep.
const b = await Browser.launch({ dir: o.dir, prefs: { "dom.quotaManager.temporaryStorage.fixedLimit": LIMIT >> 10 } });
const { log, status, until, prompt, start, type, sh, menu, press, openMenu } = guest(b);

/** Presses a button that asks once more, says yes, and waits for the page to start again. */
async function agree(label) {
  await b.js("document.body.dataset.old = 1");
  await press(label);
  await until("the question", () => b.accept().then(() => true, () => false));
  await until("a new page", async () => !(await b.js("return document.body?.dataset.old")) && (await status()) === "running");
}

let error;
try {
  await start();
  console.log(`     ${b.name}`);
  ok(await sh("pwd; id -un"), "/home/user\nuser", "the shell starts in /home/user");
  const t0 = performance.now();
  const check = await sh(`SEEDS=${o.seeds} doas filecheck ~`, 600);
  console.log(check.replace(/^/gm, "     "));
  ok(/filecheck: 0 failed$/.test(check), true, `a Linux file system, in ${((performance.now() - t0) / 1000).toFixed(1)}s`);
  await start();
  ok(await sh("doas filecheck ~ again", 60), await sh("echo 'ok   everything is as it was'; echo 'filecheck: 0 failed'"), "and after a reload");

  // The archive, against what the guest says of the same files.
  await sh("doas chown -R user:user ~; mkdir -p 'dir/\u00fcber' && echo hello >'dir/\u00fcber/file' && ln dir/*/file dir/hard && rm -f p null suid");
  const archive = await b.js(`return (async () => {
    const blob = await files.mounts[0].archive();
    return await new Promise((done) => { const r = new FileReader(); r.onload = () => done(r.result); r.readAsDataURL(blob); });
  })()`);
  const tmp = mkdtempSync(`${tmpdir()}/jarvis-home-`);
  writeFileSync(`${tmp}/a.tar`, Buffer.from(archive.slice(archive.indexOf(",") + 1), "base64"));
  const list = "find . | grep -vxE '.|./a.tar' | sort | xargs stat -c '%n %a %h %Y %F'; " +
    "find . -type f | grep -vx ./a.tar | sort | xargs sha256sum; find . -type l | sort | xargs -n 1 readlink";
  const env = { ...process.env, LC_ALL: "C" };
  execFileSync("tar", ["--no-same-owner", "-xpf", "a.tar"], { cwd: tmp, env });
  const here = execFileSync("bash", ["-c", `(${list}) | sha256sum`], { cwd: `${tmp}/user`, env }).toString();
  ok((await sh(`(${list}) | sha256sum`)).split("\n").at(-1), here.trim(), "all of it is in the archive");
  rmSync(tmp, { recursive: true });

  // Two tabs.
  const first = await b.thisTab;
  const second = await b.tab();
  await start();
  ok(await status(), "running, but files in /home will not be kept: another tab has them open", "a second tab says that it keeps nothing");
  ok(await sh("pwd; grep -c 9p.*home /proc/mounts"), "/home/user\n0", "and does not");
  await b.tab("close");
  await b.tab(first);

  // Closing the page while a program writes.
  await sh("doas rm -rf ~/* && grep -c /home /proc/mounts");
  for (let i = 0; i < 3; i++) {
    await type(`rm -f log; i=0; while [ $i -lt 100000 ]; do i=$((i + 1)); echo "line $i" >>log; echo "said $i"; done`);
    await until("some lines", async () => /said \d\d\d/.test((await log()).slice(-20)));
    await sleep(100 * i);
    const said = Number([...(await log()).matchAll(/said (\d+)\r/g)].at(-1)[1]);
    await b.open("about:blank");
    await start();
    const n = Number(await sh("wc -l <log"));
    ok([n >= said, await sh(`seq 1 ${n} | sed 's/^/line /' | cmp - log && echo same`)], [true, "same"], `closed while writing: it had said ${said} and there are ${n}`);
  }

  // No more space.
  if (/firefox/.test(b.name)) {
    ok(/No space left/.test(await sh("dd if=/dev/zero of=big bs=1M count=200", 120)), true, "a full disk says so");
    ok(await sh("wc -l <log"), await sh("tail -n 1 log | cut -d' ' -f2"), "and leaves other files alone");
    ok(await sh("rm big && echo x >small && cat small"), "x", "removing something helps");
    await start();
    ok(await sh("cat small; ls | xargs"), "x\nlog small", "also after a reload");
  }

  // The menu.
  await openMenu();
  await until("the menu", async () => /files?, /.test(await menu()));
  console.log(`     the menu: ${await menu()}`);
  if (o.shot) await b.screenshot(o.shot);
  await agree("Delete all");
  await prompt();
  ok(await sh("ls -A | xargs; touch x; ls"), ".bash_profile .bashrc\nx", "everything deleted, and a new start");

  // Damaged files are not taken for none.
  await b.js("return files.mounts[0].close()");
  await b.js(`return (async () => {
    const dir = await (await (await navigator.storage.getDirectory()).getDirectoryHandle("jarvis")).getDirectoryHandle("home");
    for (const f of ["log.0", "log.1", "data"]) {
      const w = await (await dir.getFileHandle(f, { create: true })).createWritable();
      await w.write("junk");
      await w.close();
    }
  })()`);
  await start();
  ok(/damaged/.test(await status()), true, `damaged files: ${await status()}`);
  await openMenu();
  await until("the menu", async () => /damaged/.test(await menu()));
  await agree("Delete them");
  await prompt();
  ok(await sh("touch y; ls"), "y", "and deleting them helps");
} catch (e) {
  error = e;
  console.error(String(e.stack));
}
await b.close();
endAll();
console.log(`check-home: ${count.failed} failed${error ? ", and it did not finish" : ""}`);
process.exit(count.failed || error ? 1 : 0);
