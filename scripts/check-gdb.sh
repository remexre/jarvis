#!/usr/bin/env bash
# Boots target/cheri, or the images in DIR if it is set, with the disks that are there,
# and runs linux/gdb/check.sh, which tries gdb on an example. The guest runs natively,
# or, given "node" or "firefox", in wasm: web/browser.mjs says what Firefox needs.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri} how=${1:-native}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "time gdbcheck" >"$tmp/script"
case $how in
  native) echo exit >>"$tmp/script"
    run=(target/release/jarvis-run linux --type "$tmp/script") ;;
  node) run=(node web/run-js.mjs --type "$tmp/script") ;;
  firefox) run=(node web/browser.mjs "$tmp/script" --timeout "${TIMEOUT:-600}") ;;
  *) echo "usage: $0 [native|node|firefox]" >&2; exit 2 ;;
esac
out=$dir/gdb-$how.txt
[ -w "$dir" ] || out=$tmp/out
timeout "${TIMEOUT:-600}" "${run[@]}" --dir "$dir" >"$out" || { tail -40 "$out"; exit 1; }
sed -n '/gdbcheck/,$p' "$out" | tr -d '\r'
if grep -aE "Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
grep -q "gdbcheck: 0 failed" "$out"
