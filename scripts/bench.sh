#!/usr/bin/env bash
# Times programs in the guest (linux/bench/), natively, or, given "node" or "firefox", in
# wasm. DIR is where the images are, target/cheri if it is not set. The last column is a
# checksum of what the program printed, the same wherever it runs.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri} how=${1:-native}
script=$(mktemp) bench=$PWD/linux/bench:/bench:ro
trap 'rm -f "$script"' EXIT
echo "bash /bench/bench.sh" >"$script"
case $how in
  native) echo exit >>"$script"; run=(target/release/jarvis-run linux --type "$script") ;;
  node) run=(node web/run-js.mjs --type "$script") ;;
  firefox) run=(node web/browser.mjs "$script" --timeout "${TIMEOUT:-600}") ;;
  *) echo "usage: $0 [native|node|firefox]" >&2; exit 2 ;;
esac
"${run[@]}" --dir "$dir" --mount "$bench" | tr -d '\r' | grep -aE '^bench |^jarvis: |stopped|first prompt'
