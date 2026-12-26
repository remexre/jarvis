#!/usr/bin/env bash
# Boots target/linux, or target/cheri if given "cheri", natively and in wasm with
# the same typed input, on the clock that counts steps, and expects both to pass
# linux/check.txt without disks and to end with the same output, step count and RAM.
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/linux tests=(selftest)
script=$(mktemp)
if [ "${1:-}" = cheri ]; then out=target/cheri tests+=(abitest malloctest); printf 'abitest\nmalloctest\n' >"$script"; fi
cat linux/check.txt >>"$script"
target/release/jarvis-run linux --dir "$out" --no-disks --counted --type "$script" >"$out/native.txt" &
node web/run-linux.mjs --dir "$out" --no-disks --counted --type "$script" >"$out/wasm.txt" &
wait -n
wait -n

for f in native wasm; do
  tail -1 "$out/$f.txt"
  for t in "${tests[@]}"; do
    grep -q "$t: 0 failed" "$out/$f.txt" || { echo "$f: $t failed"; exit 1; }
  done
  if grep -aE "unhandled signal|Segmentation fault|Oops|BUG:|WARNING:" "$out/$f.txt"; then
    echo "$f: something crashed"; exit 1
  fi
  # The loop, the sha256 of 4 MiB of zeroes, the archive, and awk's sum.
  for want in 20000 "bb9f8df61474d25e71fa00722318cd387396ca1736605e1248821cc0de3d3af8  -" \
    bin/busybox 6.792823429991; do
    tr -d '\r' <"$out/$f.txt" | grep -qxF -- "$want" || { echo "$f: no line '$want'"; exit 1; }
  done
  grep -q "reboot: Power down" "$out/$f.txt" || { echo "$f: no clean power-off"; exit 1; }
done
# Everything but the wall-clock time must match.
strip() { sed -E 's/ in [0-9.]+s, [0-9]+ million\/s while running//' "$1"; }
cmp <(strip "$out/native.txt") <(strip "$out/wasm.txt")
echo "native and wasm ran alike"
