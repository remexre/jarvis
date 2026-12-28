// Uses the page of examples/playground in a real browser:
//   node web/check-playground.js PROGRAM SITE [--shots DIR]
// where PROGRAM serves it, as `nix build` makes there, and SITE is what it serves.
// web/webdriver.js says what else it needs.
import { parseArgs } from "node:util";
import { results, sleep } from "./check-page.js";
import { serveStatic } from "./static-server.js";
import { Browser, endAll, start } from "./webdriver.js";

const { values: { shots }, positionals: [program, site] } = parseArgs({ allowPositionals: true, options: { shots: { type: "string" } } });
const { ok, count } = results();
const b = await Browser.launch({});

const text = (selector) => b.js("return document.querySelector(arguments[0]).textContent", selector);
const state = async () => `${await text("button")}: ${await text("#status")}`;
/** Waits until something is so. The limit is only for what never comes. */
async function until(what, get) {
  for (const end = Date.now() + 600_000; !(await get()); await sleep(20))
    if (Date.now() > end) throw new Error(`waited too long for ${what}. The page says: ${await state()}`);
}
const ready = () => until("the button", () => b.js("const e = document.querySelector('button'); return e.textContent === 'Run' && !e.disabled").catch(() => false));
const press = () => b.click("document.querySelector('button')");
const edit = (source) => b.js("const e = document.querySelector('textarea'); e.value = arguments[0]; e.dispatchEvent(new Event('input'))", source);
const source = () => b.js("return document.querySelector('textarea').value");
async function pick(name) {
  const before = await source();
  await b.js("const e = document.querySelector('select'); e.value = arguments[0]; e.dispatchEvent(new Event('change'))", name);
  await until("the sample", async () => (await source()) !== before);
}
/** The line that is marked, by its text. */
const marked = () => b.js(`const e = document.querySelector("textarea");
  return e.classList.contains("marked") ? e.value.split("\\n")[e.style.getPropertyValue("--at")].trim() : ""`);
/** Runs what is in the editor, and returns what the page then shows. Addresses are not always the same. */
async function run() {
  await press(); // returns when the page has seen it
  await ready();
  const [output, status] = [await text("pre"), await text("#status")].map((s) => s.replace(/0x[0-9a-f]{2,}/g, "ADDRESS"));
  return [output, status, await marked()];
}
const c = (body) => `#include <signal.h>\n#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\n${body}\n`;
const main = (body) => c(`int main(void) {\n${body}\n}`);

try {
  await b.open((await start(program, ["--port", "0"], /(http:\S+)/))[1]);
  await ready();

  const began = performance.now();
  const first = await run();
  console.log(`     the first run took ${Math.round(performance.now() - began)} ms`);
  ok(first, ["0\n1\n2\n3\n4\n", "SIGSEGV at line 8\nA capability violation: the pointer covers bytes 0 to 15, and this tried to write bytes 16 to 19.", "squares[i] = i * i;"], "past the end of an array");
  if (shots) await b.screenshot(`${shots}/array.png`);
  const again = performance.now();
  ok(await run(), first, "and again");
  console.log(`     which took ${Math.round(performance.now() - again)} ms`);

  await pick("length");
  ok(await run(), ["bird\n", "SIGSEGV at line 12, in memcpy()\nA capability violation: the pointer covers bytes 0 to 11, and this tried to read bytes 8 to 15.", "memcpy(reply, r->text, r->length);"], "a length that lies, in a function of libc's");
  if (shots) await b.screenshot(`${shots}/length.png`);
  await pick("number");
  ok(await run(), ["42 is at ADDRESS\n", "SIGSEGV at line 12\nA capability violation: ADDRESS has no tag, so it is only a number. A pointer loses its tag when it is made from a number, or moved far out of its bounds.", 'printf("%d\\n", *forged);'], "a number as a pointer");
  await pick("freed");
  ok(await run(), ["still here?\n", "SIGSEGV at line 13, in puts()\nAn ordinary page fault: the pointer is good, but no memory is there, as after free() or when the stack is full.", "puts(text);"], "after free()");
  await edit((await source()).replace("1000 * 1000", "100"));
  ok(await run(), ["still here?\nstill here?\n", "Exit status 0", ""], "which nothing notices if it was small, as the sample says");
  await pick("array");
  await pick("freed");
  ok((await source()).includes("size = 100;"), true, "an edited sample stays as it is");

  await edit(main(`${"\n".repeat(100)}*(volatile int *)NULL = 1;`));
  await run();
  const seen = await b.js("const e = document.querySelector('textarea'), line = parseFloat(getComputedStyle(e).lineHeight), at = e.style.getPropertyValue('--at') * line - e.scrollTop; return at > 0 && at < e.clientHeight");
  ok([await marked(), seen], ["*(volatile int *)NULL = 1;", true], "a line that is far down is scrolled to");
  if (shots) await b.screenshot(`${shots}/far.png`);

  await edit(main("char *p = malloc(10);\nfree(p);\nfree(p);"));
  ok(await run(), ["", "SIGILL at line 8, in free()", "free(p);"], "free() twice");
  await edit(main('char *s = "read only";\n*s = 0;'));
  ok((await run())[1], "SIGSEGV at line 7\nA capability violation: the pointer covers bytes 0 to 9, only for reading, and this tried to write byte 0.", "a pointer without a permission");
  await edit(main("int *p = NULL;\n*p = 1;"));
  ok((await run())[1], "SIGSEGV at line 7\nA capability violation: this is a null pointer.", "a null pointer");
  await edit(main('printf("%d\\n", *(char *)main);'));
  ok((await run())[1], "SIGSEGV at line 6\nA capability violation: a pointer to a function is sealed, so it can be called and nothing else.", "a pointer to a function, to read from");
  await edit(main("int x = 0;\nvoid (*f)(void) = (void (*)(void))&x;\nf();"));
  ok((await run())[1], "SIGSEGV at line 8\nA capability violation: that is no pointer to a function.", "a call of what is no function");
  await edit(main("void (*f)(void) = (void (*)(void))1000;\nf();\nreturn 0;"));
  ok((await run())[1], "SIGSEGV at line 7\nA capability violation: that is no pointer to a function.", "a call of a number");
  await edit(c("#include <pthread.h>\nvoid *other(void *p) {\n*(char *)p = 1;\nreturn p;\n}\nint main(void) {\npthread_t t;\npthread_create(&t, NULL, other, NULL);\npthread_join(t, NULL);\n}"));
  ok((await run()).slice(1), ["SIGSEGV at line 7\nA capability violation: this is a null pointer.", "*(char *)p = 1;"], "a fault in another thread");
  await edit(c("int down(int n) {\nchar room[1000] = {n};\nreturn down(n + 1) + room[0];\n}\nint main(void) { return down(0); }"));
  // Which of its lines it is depends on where the stack begins.
  ok((await run())[1].replace(/line [567]/, "its line"), "SIGSEGV at its line\nAn ordinary page fault: the pointer is good, but no memory is there, as after free() or when the stack is full.", "a stack that is full");
  await edit(c("void caught(int signal) {\nputs(\"caught\");\nexit(3);\n}\nint main(void) {\nsignal(SIGSEGV, caught);\nint *p = NULL;\n*p = 1;\n}"));
  ok(await run(), ["caught\n", "Exit status 3", ""], "a program that handles its fault");
  await edit(main("char line[80];\nputs(fgets(line, 80, stdin) ? line : \"nothing\");\nfputs(\"a warning\\n\", stderr);\nreturn 200;"));
  ok(await run(), ["nothing\na warning\n", "Exit status 200", ""], "one that ends by itself, and has nothing to read");

  await edit(main("int x = 1\nreturn x;"));
  const wrong = await run();
  ok([wrong[0].split("\n")[0], ...wrong.slice(1)], ["main.c:6:10: error: expected ';' at end of declaration", "It does not compile", "int x = 1"], "an error of the compiler's");
  await edit(main('puts("on and on");\nfor (;;);'));
  await press();
  await until("the program", async () => (await text("pre")) === "on and on\n");
  ok(await state(), "Stop: Running", "a loop without end runs");
  await press();
  await ready();
  ok([await text("pre"), await text("#status")], ["on and on\n", "Stopped"], "until somebody stops it");
  await edit(main('for (;;) puts("more");'));
  ok((await run())[1], "Stopped, because it prints too much", "or until it has printed too much");
  await edit(main("for (;;) memset(malloc(1000000), 1, 1000000);"));
  ok((await run())[1].split("\n")[0], "SIGKILL", "too much memory");
  await edit(main('system("pidof main | wc -w");'));
  ok(await run(), ["1\n", "Exit status 0", ""], "and nothing of those is left");
  await press();
  await until("the compiler or more", async () => (await state()).startsWith("Stop: "));
  await press();
  await ready();
  ok((await run()).slice(0, 2), ["1\n", "Exit status 0"], "stopped early, and then run again");

  await edit(main('system("doas poweroff -f");\nfor (;;);'));
  await press();
  await until("the end of the machine", async () => (await text("#status")) === "the machine has stopped");
  ok(await state(), "Run: the machine has stopped", "when the machine stops, the page says so");

  // From a server that knows nothing of what the page needs.
  await b.open((await serveStatic(site)).url);
  await ready();
  ok(await run(), first, "all of it are static files");
} catch (e) {
  console.log(`FAIL ${e.message}`);
  count.failed++;
}
await b.close();
endAll();
console.log(`playground: ${count.failed} failed`);
process.exit(count.failed ? 1 : 0);
