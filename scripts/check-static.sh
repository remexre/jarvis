#!/usr/bin/env bash
# Boots the page from plain web servers, with and without the headers for shared memory,
# in a headless Firefox, or in Chromium if $CHROMIUM says where it is: see
# web/check-static.js. SITE is the directory from scripts/build-static.mjs.
set -euo pipefail
cd "$(dirname "$0")/.."
exec node web/check-static.js --site "${SITE:-target/static}"
