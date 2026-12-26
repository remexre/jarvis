#!/usr/bin/env bash
# Boots target/cheri, or the images in DIR if it is set, with the disks that are there, and
# runs these of linux/sets: check.sh, which compiles too if there is a compiler, as setcheck;
# toolcheck.sh, for vim, tmux and git; usercheck.sh, for doas and shadow; and morecheck.sh,
# for the other programs. ONLY="setcheck ..." runs some. The guest runs natively, or, given
# "node" or "firefox", in wasm: web/browser.mjs says what Firefox needs. HOST=1 builds in a
# directory of the host.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri} how=${1:-native}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/host"
for check in ${ONLY:-usercheck setcheck toolcheck morecheck}; do echo "time ${HOST:+DIR=/mnt} $check"; done >"$tmp/script"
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
sed -n '/time .*check/,$p' "$out" | tr -d '\r'
if grep -aE "Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
for check in ${ONLY:-usercheck setcheck toolcheck morecheck}; do grep -q "$check: 0 failed" "$out"; done
