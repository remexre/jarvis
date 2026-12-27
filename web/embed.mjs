// jarvis in a page of your own. docs/embedding.md is the manual.
import { splitDisks } from "./disk.mjs";
import { Machine } from "./host.mjs";
import { unpacked } from "./unpack.mjs";

export { Machine };
export { browserFiles, canPickFolders, discardBrowserFiles, PickedFolders } from "./files.mjs";
export { isolate } from "./isolate.mjs";
export { command, events, feed, file, object, value } from "./page.mjs";

/**
 * Fetches CHERI Linux and boots it. Returns the Machine when it starts to run.
 *
 * @param {object} [o] whatever Machine takes, except `wasm`, and
 * @param {string | URL} [o.images] the directory with jarvis_wasm.wasm, fw_dynamic.bin,
 *   Image, rootfs.cpio and maybe disks/ and profile, relative to the page. Files other
 *   than disks may be packed with zstd
 * @param {{write(bytes: Uint8Array), onData(f: (data: string | Uint8Array) => void),
 *   size?: {cols, rows}, onResize?(f: (size: {cols, rows}) => void)}} [o.terminal]
 *   the console: web/term.mjs's Terminal or anything else with these methods, of
 *   which it needs the first two, or nothing for none
 */
export async function boot({ images = "images", terminal, onConsole, disks, args = "", ahead = true, ...rest } = {}) {
  if (!globalThis.crossOriginIsolated)
    throw new Error("jarvis needs shared memory, so its page has to be cross-origin isolated: have the server send two headers, or call isolate() first. See docs/embedding.md");
  const base = new URL(`${images}`.replace(/\/?$/, "/"), document.baseURI);
  const bytes = async (name) => {
    const r = await fetch(new URL(name, base));
    if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
    return unpacked(r);
  };
  const [wasm, firmware, kernel, initrd, profile, found] = await Promise.all([
    bytes("jarvis_wasm.wasm").then((b) => WebAssembly.compile(b)),
    ...["fw_dynamic.bin", "Image", "rootfs.cpio"].map(bytes),
    // Everything works without it, but programs on the disks start out slower.
    bytes("profile").catch(() => undefined),
    disks ?? splitDisks(new URL("disks", base).href),
  ]);
  // Has this browser used a disk before, beyond what listing it reads? A quarter into the one
  // with clang is what clang always reads. The guest reads the rest of that early: linux/init.
  const quarter = (d) => d.cached?.(Math.floor(d.size / 4), 1).then(() => d.name, () => undefined);
  const used = ahead ? (await Promise.all(found.map(quarter))).filter(Boolean) : [];
  const machine = new Machine({
    ...(terminal?.size && { size: terminal.size }),
    ...rest,
    ahead,
    args: `${used.length ? `ahead=${used} ` : ""}${args}`,
    wasm,
    images: { firmware, kernel, initrd, profile },
    disks: found,
    onConsole(data) {
      terminal?.write(data);
      onConsole?.(data);
    },
  });
  terminal?.onData((data) => machine.type(data));
  terminal?.onResize?.((size) => machine.resize(size));
  return machine;
}
