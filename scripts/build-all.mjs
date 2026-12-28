#!/usr/bin/env node
// Puts jarvis's own page and those of the examples into one directory, for any web server, with
// a page in front that links to them:
//   node scripts/build-all.mjs OUT PAGES.json --static DIR --images DIR --library DIR
// PAGES.json has { name, description, site } for each, where `site` is a directory with an
// index.html, which becomes NAME.html. The others are the result of scripts/build-static.mjs, and
// what its images and library are before it packs them. nix/packages/all.nix calls this.
//
// They are side by side and not in directories of their own, so that what they share has one
// address: a browser that has been to one page has most of the next. So two pages cannot have
// different files with one name, and this fails if they do.
import { existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { parseArgs } from "node:util";
import { packImages } from "./pack.mjs";

const { values: o, positionals: [out, list] } = parseArgs({
  allowPositionals: true,
  options: { static: { type: "string" }, images: { type: "string" }, library: { type: "string" } },
});
const NODE = ["node_modules", "package.json"]; // of no use to a page

/** Whether two files or directories have the same in them. */
function same(a, b) {
  if (realpathSync(a) === realpathSync(b)) return true;
  const [x, y] = [statSync(a), statSync(b)];
  if (x.isDirectory() !== y.isDirectory()) return false;
  if (!x.isDirectory()) return x.size === y.size && readFileSync(a).equals(readFileSync(b));
  const names = readdirSync(a).sort();
  return names.join("/") === readdirSync(b).sort().join("/") && names.every((f) => same(`${a}/${f}`, `${b}/${f}`));
}

mkdirSync(out, { recursive: true });
/** By name, where each file or directory is from, and which page brought it. */
const files = new Map();
function add(name, from, page, put = () => symlinkSync(realpathSync(from), `${out}/${name}`)) {
  const other = files.get(name);
  if (!other) return files.set(name, { from, page }), put();
  if (!same(from, other.from))
    throw new Error(`${page} and ${other.page} both have ${name}, and not the same. Here they are in one directory, so one of them needs another name.`);
}

const pages = JSON.parse(readFileSync(list, "utf8"));
// jarvis's own come first, with what most pages have too.
const [own] = pages;
own.site = o.static;
for (const { name, site } of pages) {
  if (!existsSync(`${site}/index.html`)) throw new Error(`${name} has no index.html in ${site}`);
  add(`${name}.html`, `${site}/index.html`, name);
  for (const f of readdirSync(site)) {
    if (f === "index.html" || NODE.includes(f)) continue;
    const from = `${site}/${f}`;
    // What is in the examples is not packed yet.
    if (site === o.static) add(f, { images: o.images, jarvis: o.library }[f] ?? from, name, () => symlinkSync(realpathSync(from), `${out}/${f}`));
    else if (existsSync(`${from}/rootfs.cpio`)) add(f, from, name, () => packImages(from, `${out}/${f}`));
    else add(f, from, name);
  }
}

const escape = (s) => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;");
const items = pages.map(({ name, title, description, site }) => {
  title ??= /<title>(.*?)<\/title>/.exec(readFileSync(`${site}/index.html`, "utf8"))[1];
  return `  <li><a href="${name}.html">${title}</a> ${escape(description)}</li>`;
});
const front = readFileSync(new URL("../examples/index.html", import.meta.url), "utf8");
writeFileSync(`${out}/index.html`, front.replace("  <!-- the pages -->", () => items.join("\n")));
