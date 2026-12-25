#!/usr/bin/env bash
# Boots target/linux natively and in wasm with the same typed input, on the
# clock that counts steps, and expects both to pass linux/check.txt and to end
# with the same output, step count and RAM.
set -euo pipefail
cd "$(dirname "$0")/.."
out=target/linux
target/release/jarvis-run linux --counted --type linux/check.txt >"$out/native.txt" &
node web/run-linux.mjs --counted --type linux/check.txt >"$out/wasm.txt" &
wait -n
wait -n

for f in native wasm; do
  tail -1 "$out/$f.txt"
  grep -q "selftest: 0 failed" "$out/$f.txt" || { echo "$f: the self-test failed"; exit 1; }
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
