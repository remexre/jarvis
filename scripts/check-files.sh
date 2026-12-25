#!/usr/bin/env bash
# Boots target/cheri, or the images in DIR if it is set, with scratch directories of
# this machine mounted, runs linux/files/check.sh there, and plays its part here. The
# guest runs natively, or, given "node" or "firefox", in wasm: web/browser.mjs says
# what Firefox needs. With "node" it also tries what the page's server should refuse.
# SEEDS sets how many random runs to do.
#
# And without directories of this machine, docs/browser-files.md:
#   store    the file system for the browser's storage, by itself and under a guest in Node
#   home     the same in the page, in Firefox, or in Chromium if $CHROMIUM says where it is
#   folder   directories that the user picks, in Chromium
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri} how=${1:-native}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
case $how in
  store) node web/check-store.mjs 100
    printf 'SEEDS=%s filecheck /home\nexit\n' "${SEEDS:-10}" >"$tmp/1"
    printf 'filecheck /home again\nexit\n' >"$tmp/2"
    for i in 1 2; do
      timeout "${TIMEOUT:-600}" node web/run-js.mjs --dir "$dir" --home "$tmp/home" --type "$tmp/$i" >"$tmp/out"
      sed -n '/# .*filecheck/,$p' "$tmp/out" | tr -d '\r'
      if grep -aE "unhandled signal|Oops|BUG:|WARNING:" "$tmp/out"; then echo "something crashed"; exit 1; fi
      grep -q "filecheck: 0 failed" "$tmp/out"
    done
    exit ;;
  home | folder) node "web/check-$how.mjs" --dir "$dir"; exit ;;
esac
mkdir "$tmp/rw" "$tmp/ro"
echo "hello from the host" >"$tmp/ro/hello"
echo "outside" >"$tmp/secret"
echo "SEEDS=${SEEDS:-10} filecheck" >"$tmp/script"
mounts=(--mount "$tmp/rw" --mount "$tmp/ro:/ro:ro")
case $how in
  native) echo exit >>"$tmp/script"
    run=(target/release/jarvis-run linux --type "$tmp/script") ;;
  node) node web/check-serve.mjs
    run=(node web/run-js.mjs --type "$tmp/script") ;;
  firefox) run=(node web/browser.mjs "$tmp/script" --timeout "${TIMEOUT:-600}") ;;
  *) echo "usage: $0 [native|node|firefox|store|home|folder]" >&2; exit 2 ;;
esac
out=$dir/files-$how.txt
[ -w "$dir" ] || out=$tmp/out
timeout "${TIMEOUT:-600}" "${run[@]}" --dir "$dir" "${mounts[@]}" >"$out" &
pid=$!
cd "$tmp/rw"
while [ ! -e ready ] && kill -0 $pid 2>/dev/null; do sleep 0.05; done
echo two >>log; seq 3001 6000 >>big; echo newer >f; echo hi >"from host"; touch go
cd - >/dev/null
wait $pid || { tail -40 "$out"; exit 1; }
sed -n '/filecheck/,$p' "$out" | tr -d '\r'
if grep -aE "unhandled signal|Oops|BUG:|WARNING:" "$out"; then echo "something crashed"; exit 1; fi
grep -q "filecheck: 0 failed" "$out"
# What is left is really here, and what was read-only is as it was.
[ "$(cat "$tmp/rw/last")" = "last words" ]
[ "$(cat "$tmp/rw/log" | tr '\n' ' ')" = "one two three " ]
[ "$(cd "$tmp/ro" && echo *) $(cat "$tmp/ro/hello")" = "hello hello from the host" ]
[ "$(stat -c '%a' "$tmp/rw/t") $(readlink "$tmp/rw/s") $(ls "$tmp/rw/g" | wc -l)" = "640 hello 501" ]
echo "files as they should be, on both sides"
