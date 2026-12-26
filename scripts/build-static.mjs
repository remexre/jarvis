#!/usr/bin/env node
// Puts everything that the page needs into one directory, for any web server:
//   node scripts/build-static.mjs [OUT] [--dir target/cheri] [--terminal target/terminal]
//                                 [--wasm FILE]
// OUT is target/static if left out. docs/static-hosting.md says what a host has to do.
//
// Modules are called .js there and not .mjs, since a browser runs only what comes as
// JavaScript, and not every server knows .mjs. What is large and not a disk is packed
// with zstd, under the same name: few servers compress such files, and web/unpack.mjs
// looks at what is in them. Needs Node 22.15 or later.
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
if (existsSync(out) && readdirSync(out).length && !existsSync(`${out}/embed.js`))
  throw new Error(`${out} has something else in it`);
rmSync(out, { recursive: true, force: true });
mkdirSync(`${out}/images`, { recursive: true });

const web = new URL("../web/", import.meta.url);
// The pages, and what they import, and so on.
const files = new Set(readdirSync(web).filter((f) => f.endsWith(".html")));
for (const f of files) {
  const text = readFileSync(new URL(f, web), "utf8").replace(/(["']\.\/)([\w-]+)\.mjs(?=["'])/g, (_, before, name) => {
    files.add(`${name}.mjs`);
    return `${before}${name}.js`;
  });
  writeFileSync(`${out}/${f.replace(/\.mjs$/, ".js")}`, text);
}
// The service worker for hosts without the headers.
cpSync(new URL("isolate-worker.js", web), `${out}/isolate-worker.js`);
// Directories of a server's computer. There are none, and not every host says 404.
writeFileSync(`${out}/mounts.json`, "[]");

const copy = (from, to) => cpSync(from, `${out}/${to}`, { dereference: true });
// 2^23 is as far back as every decoder has to be able to look.
const params = { [constants.ZSTD_c_compressionLevel]: 19, [constants.ZSTD_c_windowLog]: 23 };
const pack = (from, to) => writeFileSync(`${out}/${to}`, zstdCompressSync(readFileSync(from), { params }));
pack(o.wasm, "images/jarvis_wasm.wasm");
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
mkdirSync(`${out}/terminal`);
for (const f of readdirSync(o.terminal)) (f.endsWith(".wasm") ? pack : copy)(`${o.terminal}/${f}`, `terminal/${f}`);

const all = readdirSync(out, { recursive: true, withFileTypes: true }).filter((e) => e.isFile())
  .map((e) => ({ name: `${e.parentPath}/${e.name}`.slice(out.length + 1), size: statSync(`${e.parentPath}/${e.name}`).size }))
  .sort((a, b) => b.size - a.size);
const mb = (n) => `${(n / 1e6).toFixed(1)} MB`;
console.log(`${out}: ${all.length} files, ${mb(all.reduce((n, f) => n + f.size, 0))}. The largest is ${all[0].name}, ${mb(all[0].size)}`);
