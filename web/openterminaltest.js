// What Machine.openTerminal() has to do: docs/embedding.md. For web/check-exec.js, which runs it
// under Node, and in a page. web/check-terminal.js does it with terminals that one can see.

/** Without what moves the cursor and changes colors. */
const words = (s) => s.replace(/\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[[(][0-?]*[ -/]*[@-~]|\x1b[=>]|\r/g, "");
const sleep = (ms) => new Promise((f) => setTimeout(f, ms));

/** A terminal that keeps what it is told to show. */
class Recorder {
  text = "";
  #decoder = new TextDecoder();
  /** Waits for this before it takes more. */
  before = () => /** @type {Promise<void> | undefined} */ (undefined);
  constructor(cols, rows) {
    this.size = { cols, rows };
  }
  async write(bytes) {
    this.text += this.#decoder.decode(bytes, { stream: true });
    await this.before();
  }
  onData(f) {
    this.type = f;
  }
  onResize(f) {
    this.resize = (cols, rows) => ((this.size = { cols, rows }), f(this.size));
  }
}

/** @param {import("./jarvis/index.js").Machine} machine */
export async function test(machine) {
  const lines = [];
  const ok = (got, want, what) => {
    const same = JSON.stringify(got) === JSON.stringify(want);
    lines.push(same ? `ok   ${what}` : `FAIL ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  };
  const fails = (p) => p.then(() => "it did not fail", (e) => e.message);
  const sh = async (command, options) => (await machine.exec(command, options)).stdout.trim();
  // The limit is only for what never comes: other tests may keep every processor here busy.
  /** The states of the processes whose command is this. */
  const states = (command) => sh(`ps | sed -n 's/^ *[0-9]* *user *[0-9]* *\\([A-Z]\\).. *${command}$/\\1/p'`);
  const until = async (what, f) => {
    for (const end = Date.now() + 600_000; !(await f()); await sleep(10)) if (Date.now() > end) throw new Error(`waited too long for ${typeof what === "string" ? what : what()}`);
  };
  /** Opens one, and returns it, with ways to wait for what it shows. */
  const open = async (cols, rows, options) => {
    const screen = new Recorder(cols, rows);
    const t = await machine.openTerminal(screen, options);
    let at = 0;
    const sees = async (what) => {
      await until(() => `${what} in ${JSON.stringify(screen.text.slice(at).slice(-2000))}`, () => screen.text.slice(at).match(what)).catch((e) => (lines.push(`FAIL ${e.message}`), Promise.reject(e)));
      const m = /** @type {RegExpMatchArray} */ (screen.text.slice(at).match(what));
      const before = screen.text.slice(at, at + /** @type {number} */ (m.index));
      at += /** @type {number} */ (m.index) + m[0].length;
      return words(before);
    };
    /** Runs a command in its shell, and returns what it prints. */
    const run = async (command) => {
      // What is typed shows too, twice if the shell was not waiting for it yet, but not these.
      screen.type(`echo "<""<"; ${command}; echo ">"">"\r`);
      await sees(/<<\r\n/);
      return (await sees(/>>\r\n/)).trim();
    };
    return Object.assign(t, { screen, sees, run });
  };

  // A login shell, like the console's.
  const a = await open(100, 30);
  const b = await open(72, 20);
  ok(await a.run("id -un; pwd; shopt -q login_shell && echo login; test -t 0 -a -t 1 -a -t 2 && echo all"), "user\n/home/user\nlogin\nall", "a login shell, as user, at home, at a terminal");
  ok([await a.run("stty size"), await b.run("stty size")], ["30 100", "20 72"], "two, each with its own size");
  const [tty, other] = [await a.run("tty"), await b.run("tty")];
  ok([/^\/dev\/pts\/\d+$/.test(tty), tty !== other, await a.run("stat -c '%U %G %a' $(tty)")], [true, true, "user tty 620"], "each with its own device, which is the user's");
  // What the shell at the console was started with, but for how login and /init came to it.
  const environ = async (find) =>
    (await sh(`for p in /proc/[0-9]*; do [ "$(readlink $p/fd/0)" = ${find} ] && [ "$(tr '\\0' ' ' <$p/cmdline)" = "-bash " ] && tr '\\0' '\\n' <$p/environ; done`, { user: "root" }))
      .split("\n").filter((l) => !/^(HUSHLOGIN|OLDPWD|PWD|SHLVL|_)=/.test(l)).sort();
  const env = await environ(tty);
  ok([env, env.includes("TERM=xterm-256color")], [await environ("/dev/hvc0"), true], "with the environment of the console's");

  // Other programs.
  const c = await open(80, 24, { command: 'tty; pwd; echo "$X $TERM"; id -un; exit 3', cwd: "/usr", env: { X: "x", TERM: "vt100" }, user: "root" });
  ok([await c.exited, words(c.screen.text).split("\n").slice(1)], [{ code: 3, signal: null }, ["/usr", "x vt100", "root", ""]], "a command, elsewhere, as root, with variables, and its status");
  const d = await open(80, 24, { command: ["printf", "%s|", "a b", "$HOME"] });
  ok([await d.exited, d.screen.text], [{ code: 0, signal: null }, "a b|$HOME|"], "a program without a shell");
  ok(await fails(open(80, 24, { command: ["no-such-program"] })), "no-such-program: No such file or directory", "a program that is not there");
  ok(await fails(open(80, 24, { cwd: "/nowhere" })), "/nowhere: No such file or directory", "a directory that is not there");
  ok(await fails(open(80, 24, { user: "nobody-here" })), "nobody-here: Invalid argument", "a user that is not there");
  const small = [];
  const plain = await machine.openTerminal({ write: (bytes) => void small.push(...bytes) }, { command: "stty size; read x; echo $x" });
  await plain.type("typed\r");
  await plain.exited;
  ok(new TextDecoder().decode(new Uint8Array(small)).replaceAll("typed\r\n", "", 1).replace(/\r/g, ""), "24 80\n", "an object that only has write()");

  // Sizes.
  a.screen.type(`sh -c 'trap "stty size" WINCH; echo ready; while :; do sleep 0.1; done'\r`);
  await a.sees(/done'\r\n/);
  await a.sees(/ready\r\n/);
  a.screen.resize(133, 41);
  await a.sees(/41 133\r\n/);
  b.resize({ cols: 61, rows: 17 });
  await until("the other's", async () => (await b.run("stty size")) === "17 61");
  ok(true, true, "programs hear of a new size, each of its own");

  // Keys that are signals, and jobs.
  a.screen.type("\x03");
  await a.sees(/\^C/);
  a.screen.type("sleep 1000\r");
  await until("sleep", async () => (await states("sleep 1000")) === "S");
  a.screen.type("\x1a");
  await a.sees(/Stopped/);
  ok(/^\[1\]\+ +Stopped +sleep 1000$/.test(await a.run("jobs")), true, "^Z stops a job");
  a.screen.type("fg\r");
  await until("sleep to go on", async () => (await states("sleep 1000")) === "S");
  a.screen.type("\x03");
  ok([await a.run("jobs"), await b.run("echo here")], ["", "here"], "fg goes on with it, and ^C ends it, and nothing at the other terminal");
  const lineEditing = await open(80, 24, { command: ["cat"] });
  lineEditing.screen.type("aé\x7fb\r\x04");
  await lineEditing.exited;
  ok(lineEditing.screen.text.endsWith("\r\nab\r\n"), true, "backspace takes away a character of two bytes, and ^D is the end");

  // Much of everything.
  const long = await open(80, 24, { command: "seq 30000" });
  await long.exited;
  ok(long.screen.text === Array.from({ length: 30000 }, (_, i) => `${i + 1}\r\n`).join(""), true, "all output is there when exited resolves");
  const text = Array.from({ length: 5000 }, (_, i) => `line ${i} of what somebody pastes\n`).join("");
  const paste = await open(80, 24, { command: "stty -echo; echo ready; cat >/tmp/pasted" });
  await paste.sees(/ready/);
  await paste.type(text);
  await paste.type("\x04");
  await paste.exited;
  ok(new TextDecoder().decode(await machine.readFile("/tmp/pasted")) === text, true, "160 KB typed at once");
  // One that shows nothing more for a while. The program waits, and can be told to stop.
  const slow = await open(80, 24, { command: "trap 'exit 9' INT; echo ready; yes; exit 1" });
  let go = () => {};
  slow.screen.before = () => new Promise((f) => (go = f));
  await until("yes to wait", async () => (await states("yes")) === "S" && (await sleep(500), await states("yes")) === "S");
  const had = slow.screen.text.length;
  slow.screen.type("\x03");
  await until("yes to end", async () => (await states("yes")) === "");
  slow.screen.before = () => undefined;
  go();
  ok([await slow.exited, had < 100_000, slow.screen.text.length < 400_000], [{ code: 9, signal: null }, true, true], "a slow terminal: its program waits for it, and ^C still gets there");

  // Programs that take all of a terminal, at the same time.
  const vims = await Promise.all([[90, 25], [70, 18]].map(async ([cols, rows], i) => {
    const t = await open(cols, rows, { command: ["vim", `/tmp/vim${i}`] });
    await t.sees(/\[New\]/);
    t.screen.resize(cols + 5, rows + 5);
    t.screen.type(`isize ${i}: \x12=&columns\r x \x12=&lines\r\x1b`);
    t.screen.type(":wq\r");
    return [(await t.exited).code, await sh(`cat /tmp/vim${i}`)];
  }));
  ok(vims, [[0, "size 0: 95 x 30"], [0, "size 1: 75 x 23"]], "vim in two at once, which follows their sizes");
  a.screen.type("tmux new -s one\r");
  await a.sees(/\[one\] /);
  b.screen.type("tmux new -s two\r");
  await b.sees(/\[two\] /);
  a.screen.resize(90, 22);
  const clients = "tmux list-clients -F '#{client_tty} #{client_width}x#{client_height} #S' | sort";
  await until("tmux", async () => (await sh(clients)) === [`${tty} 90x22 one`, `${other} 61x17 two`].sort().join("\n"));
  await sh("tmux kill-server");
  await Promise.all([a.sees(/\[server exited\]|\[exited\]/), b.sees(/\[server exited\]|\[exited\]/)]);
  ok(await a.run("echo back"), "back", "tmux in two at once, and the shells after that");
  const gdb = await open(120, 30, { command: ["gdb", "-q"] });
  await gdb.sees(/\(gdb\) /);
  gdb.screen.type("print 6 * 7\r");
  await gdb.sees(/\$1 = 42/);
  gdb.screen.type("show width\r");
  await gdb.sees(/is 120\./);
  gdb.screen.type("quit\r");
  ok((await gdb.exited).code, 0, "gdb");

  // Ends.
  b.screen.type("exit 4\r");
  ok([await b.exited, await a.run("echo here"), await sh("echo here")], [{ code: 4, signal: null }, "here", "here"], "leaving one shell ends nothing else");
  await b.type("nobody is there");
  b.resize({ cols: 1, rows: 1 });
  b.kill();
  b.close();
  a.screen.type("setsid sleep 1001 & sleep 1002\r");
  await until("both", async () => (await states("sleep 100[12]")) === "S\nS");
  const shown = a.screen.text;
  a.close();
  ok(await a.exited, { code: null, signal: "SIGHUP" }, "close() hangs up");
  await until("the job to end", async () => (await states("sleep 1002")) === "");
  ok([a.screen.text === shown, await states("sleep 1001")], [true, "S"], "which ends what runs there, but not what has left it");
  const trap = await open(80, 24, { command: "trap 'echo bye >/tmp/bye; exit 5' HUP; echo ready; while :; do sleep 0.1; done" });
  await trap.sees(/ready/);
  trap.close();
  ok([await trap.exited, await sh("cat /tmp/bye")], [{ code: 5, signal: null }, "bye"], "programs can do something about it");
  const killed = await open(80, 24);
  killed.kill("SIGKILL");
  ok(await killed.exited, { code: null, signal: "SIGKILL" }, "kill()");
  const many = await Promise.all(Array.from({ length: 30 }, () => open(80, 24, { command: "tty; read x" })));
  await Promise.all(many.map((t) => t.sees(/\/dev\/pts\/\d+\r\n/)));
  ok(new Set(many.map((t) => t.screen.text)).size, 30, "30 at once");
  many.forEach((t) => t.close());
  await Promise.all(many.map((t) => t.exited));
  await until("the last to go", async () => (await sh("ls /dev/pts")) === "ptmx");
  ok(true, true, "nothing is left of all these");

  return lines;
}
/** And when the machine stops, for which `stop` has to see to it. */
export async function testEnd(machine, stop) {
  const t = await machine.openTerminal(new Recorder(80, 24));
  const why = t.exited.then(() => "it did not fail", (e) => e.message);
  await stop();
  const late = machine.openTerminal(new Recorder(80, 24)).then(() => "it did not fail", (e) => e.message);
  const got = [await why, await late];
  return got.every((s) => s === "the machine has stopped") ? "ok   when the machine stops, a terminal fails, and there are no more" : `FAIL when the machine stops: ${got}`;
}
