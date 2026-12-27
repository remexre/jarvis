// The worker of one JavaScript process. It waits to be given a process, reads
// the program through that process's own system calls, runs it and exits.
import { connect, given } from "./sys.js";
import { isNode, onParentMessage } from "./platform.js";

let sys;

const show = (v) =>
  typeof v === "string" ? v
  : v instanceof Error ? (v.stack?.includes(v.message) ? v.stack : `${v}\n${v.stack ?? ""}`).trimEnd()
  : typeof v === "bigint" ? `${v}n`
  : ArrayBuffer.isView(v) && v.length !== undefined ? `${v.constructor.name} [${[...v.subarray(0, 100)].join(", ")}${v.length > 100 ? ", ..." : ""}]`
  : typeof v === "object" && v !== null ? (safeJson(v) ?? String(v))
  : String(v);
function safeJson(v) {
  try {
    return JSON.stringify(v, (_, x) => (typeof x === "bigint" ? `${x}n` : x));
  } catch {
    return undefined;
  }
}
const printTo = (fd) => (...a) => sys.writeAll(fd, `${a.map(show).join(" ")}\n`);

function fail(e) {
  try {
    printTo(2)(`${sys.argv[0]}: ${show(e)}`);
  } finally {
    sys.exit(1);
  }
}

onParentMessage(async (m) => {
  if (m.type === "given") return given(m);
  if (m.type !== "start") return;
  const { sab, control } = m;
  sys = connect(sab, control);
  if (isNode) process.on("uncaughtException", fail);
  else {
    addEventListener("error", (e) => fail(e.error ?? e.message));
    addEventListener("unhandledrejection", (e) => fail(e.reason));
  }
  globalThis.sys = sys;
  // Standard output and error are the process's, not the browser's.
  const [out, err] = [printTo(1), printTo(2)];
  Object.assign(globalThis.console, { log: out, info: out, debug: out, warn: err, error: err });
  globalThis.close = () => sys.exit(0);
  try {
    let source;
    if (sys.argv[0] === "-e") {
      source = sys.argv[1] ?? "";
      sys.argv = ["js", ...sys.argv.slice(2)];
    } else {
      try {
        source = sys.text(sys.readFile(sys.argv[0]));
      } catch (e) {
        console.error(`js: ${e.message}`);
        sys.exit(1);
      }
    }
    source += `\n//# sourceURL=${encodeURI(sys.argv[0])}`;
    const url = isNode
      ? `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`
      : URL.createObjectURL(new Blob([source], { type: "text/javascript" }));
    await import(/* @vite-ignore */ url);
  } catch (e) {
    fail(e);
  }
  sys.exit(0);
});
