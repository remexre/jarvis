// How the directories for any web server are packed: scripts/build-static.mjs, scripts/build-all.mjs.
// Needs Node 22.15 or later.
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { constants, zstdCompressSync } from "node:zlib";

// 2^23 is as far back as every decoder has to be able to look.
const params = { [constants.ZSTD_c_compressionLevel]: 19, [constants.ZSTD_c_windowLog]: 23 };
export const pack = (from, to) => writeFileSync(to, zstdCompressSync(readFileSync(from), { params }));

/** Packs what a machine boots from. The pieces of the disks are packed already. */
export function packImages(dir, out) {
  mkdirSync(`${out}/disks`, { recursive: true });
  for (const f of ["fw_dynamic.bin", "Image", "rootfs.cpio"]) pack(`${dir}/${f}`, `${out}/${f}`);
  // Not every host says 404 for what is not there.
  if (existsSync(`${dir}/profile`)) pack(`${dir}/profile`, `${out}/profile`);
  else writeFileSync(`${out}/profile`, "");
  const disks = `${dir}/disks`;
  const pieces = existsSync(`${disks}/index.json`) ? readdirSync(disks).filter((f) => /\.gz$|^index\.json$/.test(f)) : [];
  // One by one, since a copy of a directory of the Nix store cannot be written to.
  for (const f of pieces) copyFileSync(`${disks}/${f}`, `${out}/disks/${f}`);
  if (!pieces.length) writeFileSync(`${out}/disks/index.json`, "{}");
}
