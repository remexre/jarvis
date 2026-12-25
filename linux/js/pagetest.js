#!/bin/js
// The part of linux/js/pagecheck.sh that is about sys.page.
let failures = 0;
const check = (ok, what) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures++;
};
const thrown = (f) => {
  try {
    f();
  } catch (e) {
    return e;
  }
};
const { page } = sys;

check(page.call("bin/add", 1, 2) === 3, "call() passes numbers");
check(JSON.stringify(page.call("/page/bin/echoes", null, { a: ["é"] })) === '{"args":[null,{"a":["é"]}]}', "and JSON");
check(page.call("bin/push", "x") === undefined, "and nothing");
const long = "y".repeat(200_000);
check(page.call("bin/echoes", long).args[0] === long, "200,000 characters each way");
let e = thrown(() => page.call("bin/fail"));
check(e instanceof sys.PageError && e.name === "RangeError" && e.message === "too much", "what the page throws");
check(thrown(() => page.call("bin/none")).code === "ENOENT", "a function that is not there");
check(thrown(() => page.call("text")) instanceof TypeError, "a file is not a function");
check(/spawn/.test(thrown(() => page.call("bin/upper")).message), "nor is a command with streams");
check(sys.text(sys.readFile("/page/text")).length > 0, "files are files");
check(thrown(() => sys.writeFile("/page/strict", "x"))?.code === "EBUSY", "close() reports what set() of a file() throws");

let got = 0;
sys.signal("SIGUSR1", () => got++);
let pid = sys.spawn("sh", ["sh", "-c", "usleep 100000; kill -USR1 $PPID"]);
check(page.call("bin/later", 400) === "done" && got === 1, "a signal handler runs during a call, which goes on");
sys.wait(pid);
sys.signal("SIGUSR1", () => {
  throw new Error("enough");
});
pid = sys.spawn("sh", ["sh", "-c", "usleep 100000; kill -USR1 $PPID"]);
e = thrown(() => page.call("bin/later", 1e8));
check(e?.message === "enough", "and can end it by throwing");
sys.wait(pid);

const fds = [sys.open("/page/ticks"), sys.open("/page/never")];
check(sys.poll([[fds[1], "in"]], 0.05)[0].in === false, "poll() of a file with nothing to say");
const ready = sys.poll(fds.map((fd) => [fd, "in"]), 5);
check(ready[0].in && !ready[1].in, "and of one that has something");
check(sys.text(sys.read(fds[0])) === "tick 0\n", "which is then there to read");
const nb = sys.open("/page/never", sys.O.RDONLY | sys.O.NONBLOCK);
check(thrown(() => sys.read(nb))?.code === "EAGAIN", "O_NONBLOCK");
for (const fd of [...fds, nb]) sys.close(fd);

check(new Uint8Array(await page.take("buffer")).join() === "1,2,3", "take() an ArrayBuffer");
const { port } = await page.take("port");
check((await new Promise((f) => ((port.onmessage = (m) => f(m.data)), port.postMessage(21)))) === 42, "and a MessagePort");
check(/no object today/.test((await page.take("refused").catch((e) => e)).message), "an object that the page refuses");

const t0 = sys.now(1);
for (let i = 0; i < 100; i++) page.call("bin/add", i, 1);
const t1 = sys.now(1);
for (let i = 0; i < 100; i++) sys.readFile("/page/readonly");
const t2 = sys.now(1);
console.log(`     call() takes ${((t1 - t0) * 1e4).toFixed(0)} us, reading a value ${((t2 - t1) * 1e4).toFixed(0)} us`);
console.log(`pagetest: ${failures} failed`);
sys.exit(failures ? 1 : 0);
