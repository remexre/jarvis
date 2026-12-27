// The worker that runs the machine. It moves requests between the workers of
// JavaScript processes and the guest, and between open files of /page and the page,
// and sleeps when nobody needs it.
// web/jarvis/host.js starts it.
import { Jarvis } from "./hart.js";
import * as P from "./protocol.js";
import { onParentMessage, toParent } from "./platform.js";

const SLICE = 100_000;
// With JavaScript processes about, look for their requests more often.
const SLICE_JS = 10_000;
// After a reply, hold the guest this many ms for a program that has been asking
// again quickly. A request that comes in time costs the guest no interrupt and no
// trip through its scheduler, which is most of what a call costs.
const HOLD = 0.05;
// How soon a request has to come to count as quick, without holding.
const QUICK = 0.4;
// Programs get compiled ahead once the guest has had nothing to do for this many ms: so
// many functions at once, which takes about 10 ms, and then twice as long nothing. The
// browser goes on with them meanwhile, on other threads.
const STILL = 1000;
const FUNCTIONS = 16;

let control;
let seen = 0; // messages handled
let arrived = () => {};
const typed = [];
const read = []; // answers for the disks
const answers = []; // and for the mounts
let found; // bytes to compile from
onParentMessage((m) => {
  // Firefox leaves the message out of the stack.
  if (m.type === "boot") return void boot(m).catch((e) => toParent({ type: "stopped", error: e?.stack?.includes(e.message) ? e.stack : `${e}\n${e?.stack ?? ""}` }));
  seen = (seen + 1) | 0;
  if (m.type === "type") typed.push(m.data);
  else if (m.type === "resize") size = m.size;
  else if (m.type === "crash") crashes.push(m);
  else if (m.type === "disk") read.push(m);
  else if (m.type === "mount") answers.push(m);
  else if (m.type === "ahead") found = m;
  else if (m.type === "stop") stopped = true;
  else if (m.type === "page-reply" || m.type === "page-tree") replies.push(m);
  arrived();
});
let stopped = false;
let size; // the console's, if it has changed

/**
 * Channels in use, by number. Those of JavaScript processes are { id, sab, words,
 * bytes, started, waiting, quick, replied, crash }, and those of /page { id, page }.
 */
const channels = new Map();
let processes = 0;
/** Channel numbers get reused. These do not. */
let ids = 0;
const crashes = [];
const replies = []; // from the page
let j;

async function boot({ wasm, images, args, ramMiB, disks, mounts, console, sab, ahead: may }) {
  control = new Int32Array(sab);
  j = await Jarvis.createLinux(wasm, { ...images, args, ramMiB, disks, mounts, console, js: true });
  toParent({ type: "started" });
  const start = performance.now();
  let steps = 0;
  let busy = 0;
  let last = 0; // when the guest last had something to do
  let rest = 0; // until when not to compile ahead
  if (may) ahead = "ask";
  while (!stopped) {
    const bell = Atomics.load(control, P.BELL);
    if (Atomics.load(control, P.MESSAGES) !== seen) await messages();
    let events = pass();
    const slice = processes ? SLICE_JS : SLICE;
    const now = performance.now();
    j.setTime(Math.floor((now - start) * 10_000));
    const ran = j.run(slice);
    steps += ran;
    busy += performance.now() - now;
    const out = j.readConsole();
    if (out.length) toParent({ type: "console", data: out });
    events = take() || events;
    for (let r; (r = j.nextDiskRequest()); ) toParent({ type: "disk", ...r });
    for (let m; (m = j.nextMessage()); ) toParent({ type: "mount", ...m });
    if (j.exitCode !== undefined) break;
    if (ran === slice || events || out.length) last = performance.now();
    if (ran === slice || events) continue;
    // Idle until the next timer, or until somebody rings.
    const left = () => Math.min(j.idleTicks / 10_000 - (performance.now() - now), 1000);
    const more = () => ahead && (ahead !== "take" || found);
    const from = performance.now();
    if (more() && left() > 0 && from >= Math.max(last + STILL, rest)) {
      doAhead();
      rest = 3 * performance.now() - 2 * from;
    }
    const next = more() ? Math.max(last + STILL, rest) - performance.now() : Infinity;
    const ms = Math.min(left(), Math.max(next, 1));
    if (ms > 0) Atomics.wait(control, P.BELL, bell, ms);
  }
  toParent({ type: "stopped", code: j.exitCode, steps, ms: performance.now() - start, busy });
}

/**
 * Does some of what there is to do ahead. `ahead` says what that is: "ask" the page for
 * something to compile, "take" it once it has come, or "compile" some of it.
 */
let ahead;
function doAhead() {
  if (ahead === "ask") {
    const next = j.nextAhead();
    ahead = next && "take";
    toParent(next ? { type: "ahead", ...next } : { type: "compiled", functions: j.functionsAhead });
  } else if (ahead === "take") {
    j.readAhead(found.data);
    found = undefined;
    ahead = "compile";
  } else if (!j.compileAhead(FUNCTIONS)) ahead = "ask";
}

/** Lets this worker's event loop turn until every posted message has come. */
async function messages() {
  while (Atomics.load(control, P.MESSAGES) !== seen) await new Promise((done) => (arrived = done));
  if (size) j.resizeConsole(size.cols, size.rows);
  size = undefined;
  for (const data of typed.splice(0)) j.writeConsole(data);
  for (const m of read.splice(0)) j.completeDisk(m, m.data);
  for (const m of answers.splice(0)) j.completeMessage(m, m.answer);
  for (const { id, message } of crashes.splice(0))
    for (const c of channels.values()) if (c.id === id) c.crash = message;
  for (const m of replies.splice(0)) reply(m);
}

/** Puts an answer of the page's where the driver of /page looks for it. */
function reply({ id, what, ret, data, last }) {
  for (const [ch, c] of channels) {
    if (c.id !== id) continue;
    const to = j.jsWindow(ch);
    if (!to) return;
    if (!what) {
      to.set(data);
      return j.raiseJs(ch, 0, data.length);
    }
    const head = new Int32Array(to.buffer, to.byteOffset, P.HEADER / 4);
    if (data) to.set(data, P.HEADER);
    const [at, done] = { read: [P.READ_RET, P.READ_DONE], write: [P.WRITE_RET, P.WRITE_DONE], commit: [P.COMMIT_RET, P.COMMIT_DONE] }[what];
    head[at] = ret;
    if (what === "read") head[P.READ_LAST] = last ? 1 : 0;
    head[done] = 1;
    return j.raiseJs(ch, 0, P.HEADER + (data?.length ?? 0));
  }
}
/** Tells the page what a process wants from a file of its. */
function ask(ch, c, bell) {
  c.page = true;
  const window = j.jsWindow(ch);
  if (!window) return; // it has closed since
  const what = { [P.RING_TREE]: "tree", [P.RING_READ]: "read", [P.RING_WRITE]: "write", [P.RING_COMMIT]: "commit" }[bell];
  const head = new Uint32Array(window.buffer, window.byteOffset, P.HEADER / 4);
  const at = P.HEADER + P.HALF;
  const data = what === "write" ? window.slice(at, at + Math.min(head[P.WRITE_LEN], P.HALF)) : undefined;
  toParent({ type: "page", what, id: c.id, node: head[P.NODE], how: head[P.HOW], pid: head[P.PID], data });
}

/** Hands waiting requests to the guest. Returns whether there were any. */
function pass() {
  let any = false;
  for (const [ch, c] of channels) any = passOne(ch, c) || any;
  return any;
}
function passOne(ch, c) {
  if (!c.started || c.waiting) return false;
  if (Atomics.load(c.words, P.STATE) === P.GUEST) {
    const to = j.jsWindow(ch);
    // The worker may write its header at any time, so read this once.
    const [at, len] = clip(c.words[P.IN_OFF], c.words[P.IN_LEN]);
    to.set(c.bytes.subarray(0, P.COPIED));
    if (len) to.set(c.bytes.subarray(at, at + len), at);
    j.raiseJs(ch, 0, len ? at + len : P.COPIED);
    c.quick ||= performance.now() - c.replied < QUICK;
  } else if (c.crash !== undefined) {
    const to = j.jsWindow(ch);
    const text = new TextEncoder().encode(c.crash).subarray(0, 4096);
    const head = new Int32Array(P.COPIED / 4);
    head[P.OP] = P.CRASH;
    head[P.IN_LEN] = text.length;
    to.set(new Uint8Array(head.buffer));
    to.set(text, P.HEADER);
    j.raiseJs(ch, 0, P.HEADER + text.length);
  } else return false;
  c.waiting = true;
  return true;
}

/** Acts on what the guest did. Returns whether it did anything. */
function take() {
  let any = false;
  for (let e; (e = j.nextJsEvent()); any = true) {
    const { ch, what } = e;
    if (what === 0) {
      const c = channels.get(ch);
      channels.delete(ch);
      if (c?.page) toParent({ type: "page", what: "close", id: c.id });
      if (c?.started) processes--, toParent({ type: "exit", id: c.id });
      continue;
    }
    if (what === 1) {
      channels.set(ch, { id: ++ids });
      continue;
    }
    const c = channels.get(ch);
    if (!c) continue;
    if (what > P.RING_TREE) {
      ask(ch, c, what - 1);
      continue;
    }
    if (!c.sab) {
      const sab = new SharedArrayBuffer(P.WINDOW);
      Object.assign(c, { sab, words: new Int32Array(sab), bytes: new Uint8Array(sab), started: false, waiting: false, quick: false, replied: 0 });
    }
    if (what === 1 + P.RING_SIGNAL) {
      Atomics.store(c.words, P.SIGNAL, 1);
      continue;
    }
    // A reply. The first one is the stub's greeting, and starts the worker.
    const from = j.jsWindow(ch);
    if (!from) continue; // it has closed since
    const head = new Int32Array(from.buffer, from.byteOffset, P.COPIED / 4);
    const [at, len] = clip(head[P.OUT_OFF], head[P.OUT_LEN]);
    // Leave out STATE and SIGNAL.
    c.bytes.set(from.subarray(8, P.COPIED), 8);
    if (len) c.bytes.set(from.subarray(at, at + len), at);
    c.waiting = false;
    if (c.started) {
      Atomics.store(c.words, P.STATE, P.JS);
      Atomics.notify(c.words, P.STATE);
      c.replied = performance.now();
      if (c.quick) {
        while (Atomics.load(c.words, P.STATE) === P.JS && (c.quick = performance.now() - c.replied < HOLD));
        passOne(ch, c);
      }
    } else {
      c.started = true;
      processes++;
      toParent({ type: "spawn", id: c.id, sab: c.sab });
    }
  }
  return any;
}

/** A range from somebody else, cut to the data part of a window. */
function clip(off, len) {
  const at = Math.min(Math.max(off, P.HEADER), P.WINDOW);
  return [at, Math.min(Math.max(len, 0), P.WINDOW - at)];
}
