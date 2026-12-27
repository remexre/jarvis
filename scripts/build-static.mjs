#!/usr/bin/env node
// Puts everything that the page needs into one directory, for any web server:
//   node scripts/build-static.mjs [OUT] [--dir target/cheri] [--terminal target/terminal]
//                                 [--wasm FILE]
// OUT is target/static if left out. docs/static-hosting.md says what a host has to do.
//
// What is large and not a disk is packed with zstd, under the same name: few servers compress
// such files, and web/jarvis/unpack.js looks at what is in them. Needs Node 22.15 or later.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { constants, zstdCompressSync } from "node:zlib";

const { values: o, positionals: [out = "target/static"] } = parseArgs({
  allowPositionals: true,
  options: {
    dir: { type: "string", default: "target/cheri" },
    terminal: { type: "string", default: "target/terminal" },
    wasm: { type: "string", default: "target/wasm32-unknown-unknown/release/jarvis_wasm.wasm" },
  },
});
// Never empty a directory that this did not make.
if (existsSync(out) && readdirSync(out).length && !["embed.js", "jarvis/index.js"].some((f) => existsSync(`${out}/${f}`)))
  throw new Error(`${out} has something else in it`);
rmSync(out, { recursive: true, force: true });
mkdirSync(`${out}/images`, { recursive: true });

const web = new URL("../web/", import.meta.url);
const copy = (from, to) => cpSync(from, `${out}/${to}`, { dereference: true });
// The pages, and what they import, and so on, but the library whole.
const files = new Set([...readdirSync(web).filter((f) => f.endsWith(".html")), "isolate-worker.js"]);
for (const f of files) {
  const text = readFileSync(new URL(f, web), "utf8");
  for (const [, name] of text.matchAll(/["']\.\/([\w-]+\.js)["']/g)) files.add(name);
  writeFileSync(`${out}/${f}`, text);
}
mkdirSync(`${out}/jarvis/terminal`, { recursive: true });
for (const f of readdirSync(new URL("jarvis/", web)).filter((f) => f.endsWith(".js"))) copy(new URL(`jarvis/${f}`, web), `jarvis/${f}`);
// Directories of a server's computer. There are none, and not every host says 404.
writeFileSync(`${out}/mounts.json`, "[]");

// 2^23 is as far back as every decoder has to be able to look.
const params = { [constants.ZSTD_c_compressionLevel]: 19, [constants.ZSTD_c_windowLog]: 23 };
const pack = (from, to) => writeFileSync(`${out}/${to}`, zstdCompressSync(readFileSync(from), { params }));
pack(o.wasm, "jarvis/jarvis_wasm.wasm");
for (const f of ["fw_dynamic.bin", "Image", "rootfs.cpio"]) pack(`${o.dir}/${f}`, `images/${f}`);
// Not every host says 404 for what is not there.
if (existsSync(`${o.dir}/profile`)) pack(`${o.dir}/profile`, "images/profile");
else writeFileSync(`${out}/images/profile`, "");
mkdirSync(`${out}/images/disks`);
const disks = `${o.dir}/disks`;
const pieces = existsSync(`${disks}/index.json`) ? readdirSync(disks).filter((f) => /\.gz$|^index\.json$/.test(f)) : [];
for (const f of pieces) copy(`${disks}/${f}`, `images/disks/${f}`);
if (!pieces.length) writeFileSync(`${out}/images/disks/index.json`, "{}");
// One by one, since a copy of a directory of the Nix store cannot be written to.
for (const f of readdirSync(o.terminal)) (f.endsWith(".wasm") ? pack : copy)(`${o.terminal}/${f}`, `jarvis/terminal/${f}`);

const all = readdirSync(out, { recursive: true, withFileTypes: true }).filter((e) => e.isFile())
  .map((e) => ({ name: `${e.parentPath}/${e.name}`.slice(out.length + 1), size: statSync(`${e.parentPath}/${e.name}`).size }))
  .sort((a, b) => b.size - a.size);
const mb = (n) => `${(n / 1e6).toFixed(1)} MB`;
console.log(`${out}: ${all.length} files, ${mb(all.reduce((n, f) => n + f.size, 0))}. The largest is ${all[0].name}, ${mb(all[0].size)}`);
