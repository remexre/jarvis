// @ts-nocheck
// Serves directories of this computer, for Node: runs `jarvis-run 9p`, which has the
// one implementation of what a guest may do with them (crates/9p).
import { spawn } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { ordered } from "./mount.js";

/** The one that this repository's build has, if this is in it. Otherwise the one on PATH. */
const built = fileURLToPath(new URL("../../target/release/jarvis-run", import.meta.url));
const program = process.env.JARVIS_RUN ?? (existsSync(built) ? built : "jarvis-run");

/** `DIR[:/PATH][:ro]`, as in crates/9p: a list of `{ dir, path, tag, readOnly }`. */
export function parseMounts(specs = []) {
  return specs.map((spec) => {
    const [, dir, at = ":/mnt", mode] = /^(.*?)(:\/[^:]*)?(:ro|:rw)?$/s.exec(spec);
    if (!statSync(dir, { throwIfNoEntry: false })?.isDirectory()) usage(`${dir} is not a directory`);
    const [path, readOnly] = [at.slice(1), mode === ":ro"];
    return { dir, path, readOnly, tag: path + (readOnly ? ":ro" : "") };
  }).map((m, i, all) => (all.findIndex((n) => n.path === m.path) === i ? m : usage(`two directories on ${m.path}. Say where: DIR:/PATH`)));
}
const usage = (why) => {
  throw new TypeError(why);
};
/** For programs with --mount: says what is wrong with it, and ends. */
export function orUsage(f) {
  try {
    return f();
  } catch (e) {
    if (!(e instanceof TypeError)) throw e;
    console.error(`--mount: ${e.message}`);
    process.exit(2);
  }
}

/** One client's connection to a directory: `{ send(message), close() }`. */
export function connect({ dir, readOnly }, { onMessage, onClose }) {
  const p = spawn(program, ["9p", `${dir}:/${readOnly ? ":ro" : ""}`], { stdio: ["pipe", "pipe", "inherit"] });
  let over = false;
  const end = (why) => {
    if (over) return;
    over = true;
    onClose(why);
  };
  p.on("error", (e) => end(`${program}: ${e.message}`));
  p.on("exit", () => end(`the server of ${dir} has ended`));
  p.stdin.on("error", () => {});
  // Messages start with their length.
  let chunks = [];
  let have = 0;
  p.stdout.on("data", (data) => {
    chunks.push(data);
    have += data.length;
    while (have >= 4) {
      if (chunks[0].length < 4) chunks = [Buffer.concat(chunks)];
      const size = chunks[0].readUInt32LE(0);
      if (have < size) return;
      const all = chunks.length === 1 ? chunks[0] : Buffer.concat(chunks);
      onMessage(all.subarray(0, size));
      chunks = all.length > size ? [all.subarray(size)] : [];
      have -= size;
    }
  });
  return { send: (message) => p.stdin.write(message), close: () => p.stdin.end() };
}

/** Mounts for a machine under Node: see web/jarvis/mount.js. */
export function directMounts(specs) {
  return parseMounts(specs).map((m) => {
    let c;
    return ordered(m.tag, (message) => c.send(message), (onMessage, onClose) => (c = connect(m, { onMessage, onClose })));
  });
}
