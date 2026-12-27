// Packs a Store (web/jarvis/store.js) as a tar archive, as `tar --format=pax` would.
import { bytes, isDir, S } from "./p9.js";

const TYPES = { [S.REG]: "0", [S.LNK]: "2", [S.CHR]: "3", [S.BLK]: "4", [S.DIR]: "5", [S.FIFO]: "6" };

function header({ name, mode, uid, gid, size, mtime, type, target = "", rdev = 0 }) {
  const h = new Uint8Array(512);
  const put = (at, s) => h.set(bytes(s), at);
  const number = (at, n, digits) => put(at, Math.trunc(n).toString(8).padStart(digits, "0"));
  put(0, name.slice(0, 100));
  number(100, mode & 0o7777, 7);
  number(108, uid & 0o7777777, 7);
  number(116, gid & 0o7777777, 7);
  number(124, size % 8 ** 11, 11);
  number(136, Math.max(mtime, 0) % 8 ** 11, 11);
  put(148, "        ");
  put(156, type);
  put(157, target.slice(0, 100));
  put(257, "ustar\x0000");
  number(329, rdev >>> 8 & 0xfff, 7);
  number(337, (rdev & 0xff) | (rdev >>> 12 & 0xfff00), 7);
  number(148, h.reduce((a, b) => a + b, 0), 6);
  h[154] = 0;
  return h;
}
const pad = (n) => new Uint8Array(-n & 511);

/** The archive in pieces. */
export function* tar(store) {
  const PIECE = 1 << 20;
  for (const { path, node, entry } of store.walk()) {
    const kind = node.mode & S.FMT;
    if (!TYPES[kind]) continue; // sockets, which tar does not know
    const name = isDir(node.mode) ? `${path}/` : path;
    const size = kind === S.REG && entry === undefined ? node.size : 0;
    const target = entry ?? (node.target || "");
    // What does not fit the old fields, or is not ASCII, which some readers take for Latin-1.
    const extra = [];
    if (name.length > 100 || /[^\0-\x7f]/.test(name)) extra.push(["path", name]);
    if (target.length > 100 || /[^\0-\x7f]/.test(target)) extra.push(["linkpath", target]);
    if (size >= 8 ** 11) extra.push(["size", String(size)]);
    if (node.uid > 0o7777777) extra.push(["uid", String(node.uid)]);
    if (node.gid > 0o7777777) extra.push(["gid", String(node.gid)]);
    if (node.mtime[1] || node.mtime[0] < 0) extra.push(["mtime", seconds(node.mtime)]);
    const common = { mode: node.mode, uid: node.uid, gid: node.gid, mtime: node.mtime[0] };
    if (extra.length) {
      const records = bytes(extra.map(record).join(""));
      yield header({ ...common, name: `PaxHeaders/${path.slice(-80)}`, mode: 0o644, size: records.length, type: "x" });
      yield records;
      yield pad(records.length);
    }
    yield header({ ...common, name, size, type: entry === undefined ? TYPES[kind] : "1", target, rdev: node.rdev });
    for (let at = 0; at < size; at += PIECE) {
      const piece = new Uint8Array(Math.min(PIECE, size - at));
      store.read(node, piece, at);
      yield piece;
    }
    yield pad(size);
  }
  yield new Uint8Array(1024);
}

/** A record of a pax header, which starts with its own length. */
function record([key, value]) {
  const rest = ` ${key}=${value}\n`;
  let n = rest.length;
  while (String(n).length + rest.length !== n) n = String(n).length + rest.length;
  return n + rest;
}
function seconds([sec, nsec]) {
  // Before 1970 the nanoseconds still count forwards.
  if (sec < 0 && nsec) return `-${-sec - 1}.${String(1e9 - nsec).padStart(9, "0")}`;
  return `${sec}.${String(nsec).padStart(9, "0")}`;
}
