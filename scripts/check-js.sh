#!/usr/bin/env bash
# Runs linux/js/check.sh in the guest, under Node or, if given "firefox", in a
# headless Firefox: web/browser.mjs says what that needs. SEEDS sets how many
# runs of random system calls to compare, and FIRST the first seed.
set -euo pipefail
cd "$(dirname "$0")/.."
script=$(mktemp)
echo "FIRST=${FIRST:-1} SEEDS=${SEEDS:-20} jscheck" >"$script"
out=target/cheri/js-${1:-node}-${FIRST:-1}.txt
case "${1:-node}" in
  node) run=(node web/run-js.mjs --type "$script") ;;
  firefox) run=(node web/browser.mjs "$script" --timeout "${TIMEOUT:-600}") ;;
  *) echo "usage: $0 [node|firefox]" >&2; exit 2 ;;
esac
"${run[@]}" | tee "$out"
if grep -aE "unhandled signal|Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
grep -q "jstest: 0 failed" "$out" && grep -q "jscheck: 0 failed" "$out"
