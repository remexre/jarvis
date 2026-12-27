// Where the bytes of the machine's disks come from. A disk is an object with a
// `name`, a `size` in bytes and `read(offset, length)`, which returns a promise of
// bytes. It may also have `cached(offset, length)`, which does the same if that takes no
// download, and else fails.

/** How many pieces of a disk to keep unpacked. The browser caches what it fetched. */
const KEEP = 64;

/**
 * Disks that scripts/split-disks.mjs has cut into compressed pieces, which are
 * fetched as the guest reads them. `url` is the directory with their index.json. If
 * there is none, there are no disks.
 */
export async function splitDisks(url) {
  const r = await fetch(`${url}/index.json`);
  if (r.status === 404) return [];
  if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
  return Object.entries(await r.json()).map(([name, disk]) => splitDisk(url, name, disk));
}

function splitDisk(url, name, { size, piece, pieces }) {
  const kept = new Map(); // piece number to a promise of bytes, oldest use first
  const stats = { pieces: 0, bytes: 0 };

  const get = async (n, how) => {
    const r = await fetch(`${url}/${pieces[n]}`, how);
    if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
    const packed = await r.arrayBuffer();
    const magic = new Uint8Array(packed, 0, 2);
    if (!how) {
      stats.pieces++;
      stats.bytes += packed.byteLength;
    }
    // Some servers call a .gz file a compressed answer, and then the browser unpacks it.
    if (magic[0] !== 0x1f || magic[1] !== 0x8b) return new Uint8Array(packed);
    const plain = new Blob([packed]).stream().pipeThrough(new DecompressionStream("gzip"));
    return new Uint8Array(await new Response(plain).arrayBuffer());
  };
  const want = (n, p = kept.get(n) ?? get(n)) => {
    kept.delete(n);
    kept.set(n, p);
    // One that failed is worth another try, next time.
    p.catch(() => kept.get(n) === p && kept.delete(n));
    if (kept.size > KEEP) kept.delete(kept.keys().next().value);
    return p;
  };
  // The guest may want one while this looks for it, so only those that are there are kept.
  const near = async (n) => {
    if (kept.has(n)) return want(n);
    const p = get(n, { cache: "only-if-cached", mode: "same-origin" });
    await p;
    return want(n, p);
  };
  const join = async (offset, length, want) => {
    const first = Math.floor(offset / piece);
    const last = Math.floor((offset + length - 1) / piece);
    const parts = [];
    for (let n = first; n <= last; n++) parts.push(want(n));
    const out = new Uint8Array(length);
    for (const [i, p] of (await Promise.all(parts)).entries()) {
      const at = (first + i) * piece - offset;
      const from = Math.max(0, -at);
      out.set(p.subarray(from, Math.max(from, length - at)), at + from);
    }
    return out;
  };
  return {
    name,
    size,
    stats,
    read(offset, length) {
      const out = join(offset, length, (n) => want(n));
      // Programs are mostly read forwards. Not from the first half of a piece: that is all
      // that booting reads of a disk with programs that nobody has started yet.
      const next = Math.floor((offset + length - 1) / piece) + 1;
      if (next < pieces.length && (offset + length) % piece > piece / 2) want(next).catch(() => {});
      return out;
    },
    cached: (offset, length) => join(offset, length, near),
  };
}
