#!/usr/bin/env bash
# Checks what programs see of the page around the machine: linux/js/pagecheck.sh,
# under Node or, if given "firefox", in a headless Firefox. web/browser.js says what that
# needs. DIR has the images.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri}
out=$dir/page-${1:-node}.txt
type=$(mktemp)
echo pagecheck >"$type"
case "${1:-node}" in
  node) node web/run-js.js --dir "$dir" --type "$type" --page web/pagetest.js 2>&1 | tee "$out" ;;
  firefox) node web/browser.js "$type" --dir "$dir" --path "/?page=test" --timeout "${TIMEOUT:-300}" | tee "$out" ;;
  *) echo "usage: $0 [node|firefox]" >&2; exit 2 ;;
esac
if grep -aE "unhandled signal|Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
grep -q "pagecheck: 0 failed" "$out"
