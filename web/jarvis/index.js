// jarvis in a page or a program of your own. docs/embedding.md is the manual, and types.d.ts has
// every option.
/** @import { BootOptions, Images } from "./types.js" */
import { Machine } from "./host.js";
import { loadImages } from "./images.js";
import { isNode } from "./platform.js";

export { Machine, loadImages };
export { browserFiles, canPickFolders, discardBrowserFiles, PickedFolders } from "./files.js";
export { isolate } from "./isolate.js";
export { command, events, feed, file, object, value } from "./page.js";

/**
 * Boots CHERI Linux, in a page or under Node. Returns the Machine when it starts to run. The
 * guest is up a second or two later, but it can be asked to do things at once.
 * @param {BootOptions} [options]
 */
export async function boot({ images = "images", wasm, terminal, onConsole, disks, args = "", ahead = true, ...rest } = {}) {
  if (!isNode && !globalThis.crossOriginIsolated)
    throw new Error("jarvis needs shared memory, so its page has to be cross-origin isolated: have the server send two headers, or call isolate() first. See docs/embedding.md");
  /** @type {Images} */
  const loaded = typeof images === "string" || images instanceof URL ? await loadImages(images, { wasm }) : images;
  const { firmware, kernel, initrd, profile } = loaded;
  const found = disks ?? loaded.disks;
  // Has this browser used a disk before, beyond what listing it reads? A quarter into the one
  // with clang is what clang always reads. The guest reads the rest of that early: linux/init.
  const quarter = (d) => d.cached?.(Math.floor(d.size / 4), 1).then(() => d.name, () => undefined);
  const used = ahead ? (await Promise.all(found.map(quarter))).filter(Boolean) : [];
  const machine = new Machine({
    ...(terminal?.size && { size: terminal.size }),
    ...rest,
    ahead,
    args: `${used.length ? `ahead=${used} ` : ""}${args}`,
    wasm: loaded.wasm,
    images: { firmware, kernel, initrd, profile },
    disks: found,
    onConsole(data) {
      terminal?.write(data);
      onConsole?.(data);
    },
  });
  terminal?.onData?.((data) => machine.type(data));
  terminal?.onResize?.((size) => machine.resize(size));
  return machine;
}
