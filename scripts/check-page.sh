#!/usr/bin/env bash
# Checks what programs see of the page around the machine: linux/js/pagecheck.sh,
# under Node or, if given "firefox", in a headless Firefox, and there also the demo,
# web/demo.html. web/browser.mjs says what that needs. DIR has the images.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri}
out=$dir/page-${1:-node}.txt
type=$(mktemp)
echo pagecheck >"$type"
case "${1:-node}" in
  node) node web/run-js.mjs --dir "$dir" --type "$type" --page web/pagetest.mjs 2>&1 | tee "$out" ;;
  firefox) node web/browser.mjs "$type" --dir "$dir" --path "/?page=test" --timeout "${TIMEOUT:-300}" | tee "$out" ;;
  *) echo "usage: $0 [node|firefox]" >&2; exit 2 ;;
esac
if grep -aE "unhandled signal|Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
grep -q "pagecheck: 0 failed" "$out"
[ "${1:-node}" = firefox ] || exit 0

out=$dir/page-demo.txt
node web/browser.mjs linux/js/demo.txt --dir "$dir" --path /demo.html --timeout "${TIMEOUT:-300}" | tr -d '\r' |
  sed -u 's/\x1b\[?2004[hl]//g' | tee "$out"  # bash turns bracketed paste on and off
expect() { grep -qxF -- "$1" "$out" || { echo "the demo did not say: $1"; exit 1; }; }
expect "A page with a computer in it"
expect "page: Hello from the shell/Hello from the shell"
grep -qxE "(sh|-?bash: echo): write error: Invalid argument" "$out" || { echo "the demo wrote nonsense and got no error"; exit 1; }
expect "page: 300"
expect "TYPED BY HAND"
expect "page: TYPED BY HAND"
expect "page: three3one1"
expect "bars: \"nonsense\" does not start with a number"
expect "status 1"
expect "page: trueGo on?"
expect "went on"
expect "stayed"
expect "page: true"
expect "page: false"
expect "0 0 hue"
expect "0 0 note"
expect "page: drew"
echo "the demo works"
