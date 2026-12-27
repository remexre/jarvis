// What Machine.exec(), spawn(), readFile() and writeFile() have to do: docs/embedding.md. For
// web/check-exec.js, which runs it under Node, and in a page.

/** @param {import("./jarvis/index.js").Machine} machine */
export async function test(machine) {
  const lines = [];
  const ok = (got, want, what) => {
    const same = JSON.stringify(got) === JSON.stringify(want);
    lines.push(same ? `ok   ${what}` : `FAIL ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  };
  const fails = async (p) => Promise.resolve(p).then(() => "it did not fail", (e) => e.message);
  const text = async (stream) => {
    const decoder = new TextDecoder();
    let s = "";
    for await (const part of stream) s += decoder.decode(part, { stream: true });
    return s;
  };
  const plain = { timedOut: false, truncated: false };

  // It is not up yet.
  ok(await machine.exec("echo out; echo err >&2; exit 3"), { code: 3, signal: null, stdout: "out\n", stderr: "err\n", ...plain }, "output, errors and the status");
  await machine.ready;
  ok(await machine.exec(["printf", "%s|", "a b", "$HOME", "", "é"]), { code: 0, signal: null, stdout: "a b|$HOME||é|", stderr: "", ...plain }, "arguments without a shell");
  ok((await machine.exec("id -un; pwd; echo $HOME $USER $0; tty")).stdout, "user\n/home/user\n/home/user user /usr/bin/bash\nnot a tty\n", "as user, at home, in bash, without a terminal");
  ok((await machine.exec("id -un; pwd; echo $X $PATH", { user: "root", cwd: "/etc", env: { X: "a=b", PATH: "/bin" } })).stdout, "root\n/etc\na=b /bin\n", "as root, elsewhere, with variables");
  ok((await machine.exec("id -Gn; doas id -un")).stdout.split("\n").slice(1), ["root", ""], "user can become root");

  ok(await fails(machine.exec(["no-such-program"])), "no-such-program: No such file or directory", "a program that is not there");
  ok(await fails(machine.exec("true", { cwd: "/nowhere" })), "/nowhere: No such file or directory", "a directory that is not there");
  ok(await fails(machine.exec("true", { user: "nobody-here" })), "nobody-here: Invalid argument", "a user that is not there");
  ok(await fails((async () => machine.exec([]))()), "there is no program to run", "nothing to run");
  ok((await machine.exec("kill -SEGV $$")).signal, "SIGSEGV", "a signal");

  // Input and output of any size, at once.
  const big = new Uint8Array(5 << 20).map((_, i) => (i * 7 + (i >> 9)) & 127);
  const back = await machine.exec("tee /tmp/big", { input: big });
  ok([back.stdout.length, back.stdout === new TextDecoder().decode(big), back.truncated], [big.length, true, false], "5 MiB there and back");
  ok((await machine.exec("head -c 3", { input: big })).stdout, new TextDecoder().decode(big.subarray(0, 3)), "a program that reads only some");
  ok((await machine.exec("cat; echo end")).stdout, "end\n", "no input is an end at once");
  const cut = await machine.exec("yes | head -c 100000; echo done >&2", { maxOutput: 1000 });
  ok([cut.stdout.length, cut.stderr, cut.truncated], [1000, "done\n", true], "output beyond maxOutput is dropped");

  // Ends that somebody else decides.
  const t0 = performance.now();
  const slow = await machine.exec("echo begun; sleep 1000 & sleep 1000", { timeout: 500 });
  ok([slow.signal, slow.timedOut, slow.stdout, performance.now() - t0 < 20_000], ["SIGKILL", true, "begun\n", true], "a timeout ends it, and says what there was");
  ok((await machine.exec("ps -o args | grep -c '^[s]leep 1000'")).stdout, "0\n", "and all that it started");
  const abort = new AbortController();
  const aborted = fails(machine.exec("sleep 1000", { signal: abort.signal }));
  setTimeout(() => abort.abort(new Error("enough")), 200);
  ok(await aborted, "enough", "an AbortSignal");
  ok(await fails(machine.exec("true", { signal: abort.signal })), "enough", "one from before");
  ok((await machine.exec("(sleep 2; echo late) & echo early")).stdout, "early\n", "it ends when the program does, not what it left behind");

  // Talking to one.
  const bc = machine.spawn("while read a; do echo \"<$a>\"; done; exit 7");
  const read = bc.stdout[Symbol.asyncIterator]();
  const say = async (s) => {
    await bc.stdin.write(`${s}\n`);
    return new TextDecoder().decode((await read.next()).value);
  };
  ok([await say("one"), await say("two")], ["<one>\n", "<two>\n"], "spawn() is a conversation");
  bc.stdin.end();
  ok([await bc.exited, (await read.next()).done], [{ code: 7, signal: null }, true], "until the end of its input");
  const trap = machine.spawn("trap 'echo caught; exit 5' TERM; echo ready; while :; do sleep 0.1; done");
  const out = text(trap.stdout);
  for await (const _ of (async function* () { while (!(await machine.exec("ps -o args | grep -c '[c]aught'")).stdout.startsWith("1")) yield; })());
  await new Promise((f) => setTimeout(f, 300));
  trap.kill();
  ok([await trap.exited, await out], [{ code: 5, signal: null }, "ready\ncaught\n"], "kill() is SIGTERM");
  const sleeper = machine.spawn(["sleep", "1000"]);
  sleeper.kill("SIGINT");
  ok(await sleeper.exited, { code: null, signal: "SIGINT" }, "no signal is ignored");
  ok(await fails((async () => trap.kill("SIGNONE"))()), "no signal SIGNONE", "a signal that is not there");

  // Many at once: more than the machine has channels.
  const many = await Promise.all(Array.from({ length: 100 }, (_, i) => machine.exec(`echo ${i}; exit ${i}`)));
  ok(many.every(({ code, stdout }, i) => code === i && stdout === `${i}\n`), true, "100 at once");

  // Files.
  await machine.writeFile("/tmp/a/b/file", "text\n");
  ok(new TextDecoder().decode(await machine.readFile("/tmp/a/b/file")), "text\n", "a file there and back");
  ok((await machine.exec("stat -c '%U %a' /tmp/a/b/file")).stdout, "user 644\n", "it is the user's");
  await machine.writeFile("/usr/bin/greet", "#!/bin/sh\necho \"hello $1\"\n", { user: "root", mode: 0o755 });
  ok((await machine.exec(["greet", "you"])).stdout, "hello you\n", "a new program");
  const bytes = new Uint8Array(300_000).map((_, i) => (i * i) >> 3);
  await machine.writeFile("with space", bytes);
  const same = await machine.readFile("/home/user/with space");
  ok([same.length, same.every((b, i) => b === bytes[i])], [bytes.length, true], "bytes, in a user's directory");
  ok(/No such file/.test(await fails(machine.readFile("/none"))), true, "a file that is not there");
  ok(/Permission denied/.test(await fails(machine.writeFile("/etc/passwd", "x"))), true, "a file that is not the user's");

  ok((await machine.exec("ls -a /page; ls /page/.exec")).stdout, ".\n..\n.exec\n", "users cannot look into what does this");
  // And when the machine is gone.
  const last = fails(machine.exec("sleep 1000"));
  await machine.exec("true");
  machine.stop();
  await machine.stopped;
  ok(await last, "the machine has stopped", "what runs when the machine stops fails");
  ok(await fails((async () => machine.exec("true"))()), "the machine has stopped", "and so does what comes later");
  return lines;
}
