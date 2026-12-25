// Reads files that scripts/build-static.mjs may have packed with zstd.

/**
 * The bytes of a response, unpacked if they are packed. It goes by what is in them, not
 * by a name or a header, so the same code reads both, and it does not matter if the
 * server had the browser unpack them already.
 * @param {Response} response
 * @returns {Promise<Uint8Array>}
 */
export async function unpacked(response) {
  const data = new Uint8Array(await response.arrayBuffer());
  if (![0x28, 0xb5, 0x2f, 0xfd].every((b, i) => data[i] === b)) return data;
  // No browser lets pages use its own zstd yet.
  const { decompress } = await import("./fzstd.mjs");
  return decompress(data);
}
