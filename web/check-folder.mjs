// Tests folders that the user picks, in a real Chromium:
//   CHROMIUM=... node web/check-folder.mjs [--dir target/cheri] [--shot PNG] [--picker]
// With --picker it goes through the browser's own dialogs, for which it needs a display
// without a window manager (Xvfb), xdotool, and an English Chromium. Without, a directory
// of the browser's private storage stands in for one that was picked.
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { parseArgs } from "node:util";
import { guest, results, sleep } from "./check-page.mjs";
import { Browser, endAll } from "./webdriver.mjs";

const { values: o } = parseArgs({ options: { dir: { type: "string", default: "target/cheri" }, shot: { type: "string" }, picker: { type: "boolean", default: false } } });
const { ok, count } = results();
const tmp = mkdtempSync(`${tmpdir()}/jarvis-folder-`);
const profile = `${tmp}/profile`;
const real = `${tmp}/work`;
mkdirSync(real);
const b = await Browser.launch({ dir: o.dir, headless: !o.picker, args: [`--user-data-dir=${profile}`, "--disable-gpu"] });
const { log, status, until, sh, start, type, menu, press, openMenu } = guest(b);
const xdotool = (...a) => execFileSync("xdotool", a.map(String)).toString().trim();

/** The folder from the outside: through the browser, or for what it is. */
const outside = o.picker
  ? {
      read: async (f) => readFileSync(`${real}/${f}`, "utf8"),
      write: async (f, s) => writeFileSync(`${real}/${f}`, s),
      remove: async (f) => rmSync(`${real}/${f}`),
      list: async () => readdirSync(real).sort(),
    }
  : Object.fromEntries(
      Object.entries({
        read: "return (await (await dir.getFileHandle(f)).getFile()).text()",
        write: "const w = await (await dir.getFileHandle(f, { create: true })).createWritable(); await w.write(s); await w.close()",
        remove: "await dir.removeEntry(f)",
        list: "const l = []; for await (const k of dir.keys()) l.push(k); return l.sort()",
      }).map(([name, body]) => [name, (...a) => b.js(`const [f, s] = arguments; return (async () => { const dir = await showDirectoryPicker(); ${body} })()`, ...a)]),
    );

/** Presses "Add a folder", and answers what the browser asks. */
async function pick() {
  if (!o.picker) return press("Add a folder");
  // The browser wants a real click.
  await until("the button", async () => /Add a folder/.test(await menu()));
  await b.click("[...document.querySelectorAll('.files button')].find((b) => b.textContent === 'Add a folder')");
  const dialog = await until("the dialog", () => {
    try {
      return xdotool("search", "--name", "^Select ").split("\n")[0];
    } catch {}
  });
  xdotool("windowfocus", dialog);
  await sleep(300);
  xdotool("key", "slash");
  await sleep(300);
  xdotool("type", `${real.slice(1)}/`);
  await sleep(500);
  xdotool("key", "Return");
  await allow();
}
/** Presses "Allow" in the browser's bubble, which has the focus on the other button. */
async function allow() {
  await sleep(1200);
  if (o.shot) execFileSync("import", ["-window", "root", `${o.shot}.dialog.png`]);
  xdotool("key", "Tab");
  await sleep(200);
  xdotool("key", "Return");
  await sleep(500);
}

let error;
try {
  if (!o.picker)
    await b.preload(`globalThis.showDirectoryPicker = async () => (await navigator.storage.getDirectory()).getDirectoryHandle("work", { create: true });`);
  await start();
  console.log(`     ${b.name}, ${o.picker ? "with its dialogs" : "with private storage for a folder"}`);
  await outside.write("hello", "hello from outside\n");
  ok(await sh("ls /media"), "", "no folders yet");
  await openMenu();
  await pick();
  await until("the folder", async () => /\/media\/work/.test(await menu()));
  if (o.shot) await b.screenshot(o.shot);
  ok(await sh("ls /media; cat /media/work/hello; cd /media/work"), "work\nhello from outside", "a picked folder is there while the machine runs");
  ok(await sh("echo one >a; cat a; echo two >>a; sync; cat a; stat -c '%s %a %F' a"), "one\none\ntwo\n8 755 regular file", "writing");
  const saved = () => until("everything to be saved", () => b.js("return files.mounts.at(-1).unsaved === 0"));
  await saved();
  ok(await outside.read("a"), "one\ntwo\n", "and it is in the folder");
  ok(await sh("filetest 1 300 t && filetest 2 300 t", 300), "filetest: seed 1 passed\nfiletest: seed 2 passed", "random reads and writes");
  ok(await sh("mkdir -p d/e; echo x >d/e/f; mv d g; find g; mv a g/b; cat g/b; ls"), "g\ng/e\ng/e/f\none\ntwo\ng      hello  t", "directories, and moving things");
  ok(await sh("echo new >c; echo old >c2; mv c c2; cat c2; ls c; rm c2 t; rm -r g; ls"), "new\nls: c: No such file or directory\nhello", "replacing and removing");
  ok(await sh("exec 3<>u; echo kept >&3; rm u; cat /proc/self/fd/3; exec 3>&-; ls"), "kept\nhello", "an open file outlives its name");
  ok(await sh("ln -s hello l; ln hello l; mkfifo p; ls"), "ln: l: Operation not permitted\nln: l: Operation not permitted\nmkfifo: p: Operation not permitted\nhello", "no links and pipes");
  ok(await sh("cp /bin/filetest .; ./filetest 1 10 z; rm z filetest"), "filetest: seed 1 passed", "a program runs from there");
  ok(await sh("chmod 600 hello; stat -c %a hello; cp -p /init i; echo $?; rm i"), "755\n0", "modes and times go nowhere, without a word");
  ok(await sh("echo 1 >old; sleep 1; echo 2 >new; [ new -nt old ] && echo newer; sleep 2; [ new -nt old ] && echo newer; rm new old"), "newer\nnewer", "but the order of changes holds, saved or not");
  const t0 = performance.now();
  ok(await sh("mkdir many; i=0; while [ $i -lt 100 ]; do echo $i >many/$i; i=$((i + 1)); done; ls many | wc -l; cat many/99"), "100\n99", "100 files");
  const t1 = performance.now();
  await saved();
  console.log(`     in ${((t1 - t0) / 1000).toFixed(1)}s, and ${((performance.now() - t1) / 1000).toFixed(1)}s more until they were saved`);
  ok(await sh("rm -r many; ls"), "hello", "and gone again");

  // What somebody else does there.
  await sh("cat hello");
  await outside.write("hello", "something else, and longer\n");
  await outside.write("new", "new\n");
  ok(await sh("cat hello new"), "something else, and longer\nnew", "changes from outside");
  await outside.remove("new");
  ok(await sh("cat new; ls"), "cat: can't open 'new': No such file or directory\nhello", "and removals");
  console.log(`     .git: ${await sh("mkdir .git && echo yes; rm -rf .git")}`);

  // Closing the page: what a program has closed a while ago is there, and files are whole.
  await sh("seq 1 20000 >big; sleep 2; echo last >fresh");
  await until("a question before leaving", () => b.js("return files.mounts.at(-1).unsaved > 0")).catch(() => {});
  await saved();
  await start();
  await openMenu();
  await until("the folder", async () => /\/media\/work/.test(await menu()));
  const again = await b.js("return files.mounts.at(-1).list()");
  console.log(`     after a reload: ${JSON.stringify(again)}`);
  if (!again[0].connected) {
    ok(await sh("ls /media"), "", "not there until the user allows it again");
    await b.click("[...document.querySelectorAll('.files button')].find((b) => b.textContent === 'Allow again')");
    await allow();
    await until("the folder", () => b.js("return files.mounts.at(-1).list()[0].connected"));
  }
  ok(await sh("cd /media/work; tail -n 1 big; cat fresh; ls"), "20000\nlast\nbig    fresh  hello", "after a reload");

  // Taking it away, and read-only.
  await press("Remove");
  await until("the folder to go", async () => !/\/media\/work/.test(await menu()));
  ok(await sh("cd /; ls /media"), "", "removed from jarvis");
  ok(await outside.list(), ["big", "fresh", "hello"], "and the folder is as it was");
  await b.js("document.querySelector('.files input').click()");
  await pick();
  await until("the folder", async () => /work, read-only/.test(await menu()));
  ok(await sh("cd /media/work; echo x >hello; echo x >y; rm hello; mkdir d; mv hello z; cat hello"), [
    "sh: can't create hello: Read-only file system", "sh: can't create y: Read-only file system",
    "rm: can't remove 'hello': Read-only file system", "mkdir: can't create directory 'd': Read-only file system",
    "mv: can't rename 'hello': Read-only file system", "something else, and longer"].join("\n"), "read-only");
} catch (e) {
  error = e;
  console.error(String(e.stack));
}
await b.close();
endAll();
rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
console.log(`check-folder: ${count.failed} failed${error ? ", and it did not finish" : ""}`);
process.exit(count.failed || error ? 1 : 0);
