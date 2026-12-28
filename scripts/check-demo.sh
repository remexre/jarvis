#!/usr/bin/env bash
# Checks the page of examples/demo in a headless Firefox: types examples/demo/check.txt there,
# and looks at what the page and the shell say. web/browser.js says what that needs.
#   check-demo.sh PROGRAM    the one that serves it, which `nix build` makes there
set -euo pipefail
cd "$(dirname "$0")/.."
out=${OUT:-target/demo.txt}
exec 3< <(exec "$1" --port 0)
trap "kill $!" EXIT
until [[ ${url:-} = http* ]]; do read -r url <&3; done  # it says more than that
node web/browser.js examples/demo/check.txt --url "$url/" --timeout "${TIMEOUT:-300}" | tr -d '\r' |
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
