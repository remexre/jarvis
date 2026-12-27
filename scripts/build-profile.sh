#!/usr/bin/env bash
# Runs the lines of $SCRIPT, or linux/profile.txt, in the guest, natively, and writes what they mostly
# run to DIR/profile, target/cheri/profile if DIR is not set: docs/speed.md. Pages compile
# that code first. A profile only fits the programs that it was made with, and says nothing
# about others. Needs jarvis-run, and whatever disks there are.
set -euo pipefail
[ -n "${SCRIPT:-}" ] || cd "$(dirname "$0")/.."
dir=${DIR:-target/cheri} out=${1:-${DIR:-target/cheri}/profile}
log=$(mktemp)
trap 'rm -f "$log"' EXIT
${JARVIS_RUN:-target/release/jarvis-run} linux --dir "$dir" --counted --type "${SCRIPT:-linux/profile.txt}" --profile "$out" >"$log" || { tail -40 "$log"; exit 1; }
if grep -aE "Oops|BUG:|WARNING:" "$log"; then echo "something crashed"; exit 1; fi
tail -1 "$log"
[ -z "${VERBOSE:-}" ] || cat "$log"
wc -c "$out"
