#!/usr/bin/env bash
# Boots target/cheri, or the images in DIR if it is set, with the disks that are there,
# and runs linux/sets/check.sh, which compiles too if there is a compiler. The guest runs
# natively, or, given "node" or "firefox", in wasm: web/browser.mjs says what Firefox
# needs. HOST=1 builds in a directory of the host.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri} how=${1:-native}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/host"
echo "time ${HOST:+DIR=/mnt} setcheck" >"$tmp/script"
mount=(${HOST:+--mount "$tmp/host"})
case $how in
  native) echo exit >>"$tmp/script"
    run=(target/release/jarvis-run linux --type "$tmp/script") ;;
  node) run=(node web/run-js.mjs --type "$tmp/script") ;;
  firefox) run=(node web/browser.mjs "$tmp/script" --timeout "${TIMEOUT:-600}") ;;
  *) echo "usage: $0 [native|node|firefox]" >&2; exit 2 ;;
esac
out=$dir/sets-$how.txt
[ -w "$dir" ] || out=$tmp/out
timeout "${TIMEOUT:-600}" "${run[@]}" --dir "$dir" "${mount[@]}" >"$out" || { tail -40 "$out"; exit 1; }
sed -n '/setcheck/,$p' "$out" | tr -d '\r'
if grep -aE "Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
grep -q "setcheck: 0 failed" "$out"
