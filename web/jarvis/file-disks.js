// Disk images in files, for Node. web/jarvis/disk.js says what a disk is.
import { builtin } from "./platform.js";

const { fstatSync, openSync, readdirSync, readSync } = builtin("node:fs");
const { basename } = builtin("node:path");

/**
 * The disks in `files`, and in `dir`/disks if a `dir` is given, by name.
 * @param {string[]} [files]
 * @param {string} [dir]
 * @returns {(import("./types.js").Disk & { readNow(offset: number, length: number): Uint8Array })[]}
 */
export function fileDisks(files = [], dir) {
  const own = (() => {
    try {
      return dir === undefined ? [] : readdirSync(`${dir}/disks`);
    } catch (e) {
      if (e.code === "ENOENT") return [];
      throw e;
    }
  })();
  const all = [...files, ...own.filter((f) => f.endsWith(".img")).map((f) => `${dir}/disks/${f}`)];
  const disks = all.map((path) => {
    const fd = openSync(path);
    const readNow = (offset, length) => {
      const data = new Uint8Array(length);
      return data.subarray(0, readSync(fd, data, 0, length, offset));
    };
    const name = basename(path).replace(/\.[^.]*$/, "");
    return { name, size: fstatSync(fd).size, readNow, read: async (o, n) => readNow(o, n) };
  });
  return disks.sort((a, b) => (a.name < b.name ? -1 : 1));
}
