// What linux/js/pagecheck.sh expects of the page around it. Works in a page and
// in Node: scripts/check-page.sh runs both.
import { command, feed, file, object, value } from "./jarvis/page.js";

const wait = (ms, signal) =>
  new Promise((done, fail) => {
    const t = setTimeout(done, ms);
    signal?.addEventListener("abort", () => (clearTimeout(t), fail(signal.reason)));
  });
const refused = (code) => Object.assign(new Error("the page says no"), { code });

export function offer(machine) {
  const box = (at = "") => value({ get: () => at, set: (s) => void (at = s) });
  const log = [];
  const news = feed();
  let slow = "old";
  let bytes = new Uint8Array();
  let sunk = 0;

  machine.expose({
    text: box("hello"),
    empty: box(),
    readonly: value({ get: () => 42 }),
    writeonly: value({ set: (s) => void log.push(`set ${s}`) }),
    json: value({ get: () => ({ a: [1, 2] }) }),
    slow: value({ get: () => slow, set: (s) => wait(300).then(() => void (slow = s)) }),
    never: value({ get: ({ signal }) => wait(1e9, signal).catch((e) => (log.push("never: aborted"), Promise.reject(e))) }),
    refuses: value({ get: () => Promise.reject(refused("EACCES")), set: () => Promise.reject(refused("EBUSY")) }),
    broken: value({ get: () => undefined.x }),
    once: file({ set: (s) => void log.push(`once ${s}`) }),
    strict: file({ set: () => Promise.reject(refused("EBUSY")) }),
    exact: file({ get: () => bytes, set: (_, c) => void (bytes = c.bytes) }),
    big: file({ get: () => Uint8Array.from({ length: 1_000_000 }, (_, i) => i * 7 + (i >> 8)) }),
    sink: file({
      async write(b) {
        await wait(1);
        if (sunk + b.length > 200_000) throw refused("ENOSPC");
        sunk += b.length;
      },
    }),
    sunk: value({ get: () => sunk }),
    ticks: file({
      async *get({ signal }) {
        try {
          for (let i = 0; ; i++) {
            yield `tick ${i}\n`;
            await wait(20, signal);
          }
        } finally {
          log.push("ticks: ended");
        }
      },
    }),
    news,
    log: value({ get: () => log.splice(0).join("\n") }),
    gone: value({ get: ({ signal }) => (log.push("gone: read"), wait(1e9, signal)) }),
    buffer: object(({ transfer }) => transfer(Uint8Array.of(1, 2, 3).buffer)),
    port: object(({ signal, transfer }) => {
      const { port1, port2 } = new MessageChannel();
      port1.onmessage = ({ data }) => port1.postMessage(data * 2);
      signal.addEventListener("abort", () => (port1.close(), log.push("port: process ended")));
      return { port: transfer(port2) };
    }),
    refused: object(() => Promise.reject(new Error("no object today"))),
    bin: {
      add: (a, b) => a + b,
      numbers: async function* (n) {
        for (let i = 0; i < n; i++) yield i;
      },
      fail: () => Promise.reject(new RangeError("too much")),
      echoes: (...args) => ({ args }),
      big: (n) => "x".repeat(n),
      later: (ms) => wait(ms).then(() => "done"),
      push: (s) => void news.push(s),
      withdraw: (path) => void machine.withdraw(path),
      expose: (path, text) => void machine.expose(path, value({ get: () => text })),
      many: (n) => void machine.expose("many", Object.fromEntries(Array.from({ length: n }, (_, i) => [`${"long-name-".repeat(9)}${i}`, box(String(i))]))),
      status: command(({ argv }) => Number(argv[1])),
      where: command(({ cwd, env, stdout }) => void stdout.write(`${cwd} ${env.PAGETEST}\n`)),
      upper: command(async ({ stdin, stdout }) => {
        const d = new TextDecoder();
        for await (const b of stdin) await stdout.write(d.decode(b, { stream: true }).toUpperCase());
      }),
      first: command(async ({ stdin, stdout }) => {
        for await (const l of stdin.lines()) return void (await stdout.write(`${l}\n`));
      }),
      both: command(async ({ stdout, stderr }) => {
        await stdout.write("out\n");
        await stderr.write("err\n");
      }),
      forever: command(({ signal }) => (log.push("forever: runs"), wait(1e9, signal).catch(() => void log.push("forever: aborted")))),
      yes: command(async ({ stdout, signal }) => {
        signal.addEventListener("abort", () => log.push("yes: aborted"));
        for (;;) await stdout.write("y\n");
      }),
    },
  });
}
