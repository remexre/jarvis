// Reads files that scripts/build-static.mjs may have packed with zstd.

/**
 * The bytes of a file, unpacked if they are packed. It goes by what is in them, not by a name or a
 * header, so the same code reads both, and it does not matter if a server had the browser unpack
 * them already.
 * @param {Uint8Array<ArrayBuffer>} data
 * @returns {Promise<Uint8Array<ArrayBuffer>>}
 */
export async function unpack(data) {
  if (![0x28, 0xb5, 0x2f, 0xfd].every((b, i) => data[i] === b)) return data;
  // No browser lets pages use its own zstd yet.
  const { decompress } = await import("./fzstd.js");
  return decompress(data);
}
