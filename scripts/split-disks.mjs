// Cuts disk images into gzipped pieces for web/jarvis/disk.js to fetch:
//   node scripts/split-disks.mjs DIR [IMAGES]
// takes every NAME.img in IMAGES, or DIR, and writes DIR/index.json and the pieces.
// They are named by their contents, so a browser can cache them for good, and an
// image that changed a little shares most of its pieces with the last one.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { promisify } from "node:util";
import { gzip } from "node:zlib";

const PIECE = 1 << 20;
const [dir, images = dir] = process.argv.slice(2);
if (!dir) throw new Error("usage: node scripts/split-disks.mjs DIR [IMAGES]");
mkdirSync(dir, { recursive: true });
const pack = promisify(gzip);
const used = new Set(["index.json"]);

async function piece(plain) {
  const name = `${createHash("sha256").update(plain).digest("hex").slice(0, 32)}.gz`;
  used.add(name);
  if (!existsSync(`${dir}/${name}`)) writeFileSync(`${dir}/${name}`, await pack(plain, { level: 9 }));
  return name;
}
const index = {};
for (const f of readdirSync(images).filter((f) => f.endsWith(".img")).sort()) {
  const data = readFileSync(`${images}/${f}`);
  const pieces = [];
  for (let at = 0; at < data.length; at += 4 * PIECE) {
    const some = [0, 1, 2, 3].map((i) => data.subarray(at + i * PIECE, at + (i + 1) * PIECE));
    pieces.push(...(await Promise.all(some.filter((p) => p.length).map(piece))));
  }
  index[f.slice(0, -4)] = { size: data.length, piece: PIECE, pieces };
  const packed = pieces.reduce((n, p) => n + statSync(`${dir}/${p}`).size, 0);
  console.log(`${f}: ${pieces.length} pieces, ${(packed / 1e6).toFixed(1)} MB of ${(data.length / 1e6).toFixed(1)} MB`);
}
writeFileSync(`${dir}/index.json`, JSON.stringify(index));
for (const f of readdirSync(dir)) if (f.endsWith(".gz") && !used.has(f)) rmSync(`${dir}/${f}`);
