// Gets what a machine boots from, for boot(): docs/embedding.md.
/** @import { Disk, Images, LoadOptions } from "./types.js" */
import { splitDisks } from "./disk.js";
import { builtin, isNode } from "./platform.js";
import { unpack } from "./unpack.js";

/** The hart, beside this file. */
const WASM = new URL("./jarvis_wasm.wasm", import.meta.url);

/**
 * Loads images, for more than one machine to boot from. In a page, `where` is the address of their
 * directory, relative to the page. Under Node it can also be a path, or a `file:` URL.
 * @param {string | URL} where
 * @param {LoadOptions} [o]
 * @returns {Promise<Images>}
 */
export async function loadImages(where, { wasm = WASM } = {}) {
  const dir = directory(where);
  const [module, firmware, kernel, initrd, profile, disks] = await Promise.all([
    wasm instanceof WebAssembly.Module ? wasm : readWasm(wasm),
    ...["fw_dynamic.bin", "Image", "rootfs.cpio"].map((f) => dir.read(f).then(unpack)),
    // Everything works without it, but programs on the disks start out slower.
    dir.read("profile").then(unpack).catch(() => undefined),
    dir.disks(),
  ]);
  return /** @type {Images} */ ({ wasm: module, firmware, kernel, initrd, profile, disks });
}

const isRemote = (where) => /^https?:/.test(String(where));

/** @param {string | URL} where */
function directory(where) {
  if (isNode && !isRemote(where)) {
    const { readFile } = builtin("node:fs/promises");
    const { fileURLToPath } = builtin("node:url");
    const dir = /^file:/.test(String(where)) ? fileURLToPath(where) : String(where);
    return {
      read: async (name) => new Uint8Array(await readFile(`${dir}/${name}`)),
      /** @returns {Promise<Disk[]>} */
      disks: async () => (await import("./file-disks.js")).fileDisks([], dir),
    };
  }
  const base = new URL(`${where}`.replace(/\/?$/, "/"), globalThis.document?.baseURI);
  return {
    read: (name) => get(new URL(name, base)),
    disks: () => splitDisks(new URL("disks", base).href),
  };
}

async function get(url) {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
  return new Uint8Array(await r.arrayBuffer());
}
/** @param {string | URL} where */
async function readWasm(where) {
  const local = isNode && !isRemote(where);
  const bytes = local ? new Uint8Array(await builtin("node:fs/promises").readFile(where)) : await get(new URL(where, globalThis.document?.baseURI));
  return WebAssembly.compile(await unpack(bytes));
}
