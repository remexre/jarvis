#!/usr/bin/env bash
# Uses the page's terminal in a headless Firefox: see web/check-terminal.mjs. DIR has
# the images. Needs target/terminal from scripts/build-terminal.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri}
node web/check-terminal.mjs --dir "$dir" "$@" | tee "$dir/terminal.txt"
