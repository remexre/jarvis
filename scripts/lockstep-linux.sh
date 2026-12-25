#!/usr/bin/env bash
# Runs windows of a Linux boot in lockstep with Sail, several at a time:
#
#   scripts/lockstep-linux.sh SCRIPT FIRST LAST STRIDE LENGTH [DIR [ORACLE]]
#
# compares LENGTH steps from each of FIRST, FIRST+STRIDE, ... below LAST. With
# LENGTH equal to STRIDE nothing is left out. Fails if any window does. DIR has
# the images to boot, target/linux if not given, and ORACLE is the Sail build,
# target/sail/stock.so if not given.
set -euo pipefail
cd "$(dirname "$0")/.."
script=$1 first=$2 last=$3 stride=$4 length=$5 dir=${6:-target/linux} lib=${7:-target/sail/stock.so}
out=$(mktemp -d)
seq "$first" "$stride" "$((last - 1))" |
  xargs -P "$(nproc)" -I{} sh -c \
    'target/release/jarvis-cosim "$5" linux --skip {} --steps "$1" "$2" "$4" >"$3/{}" ||
       { echo "FAILED at {}: $3/{}"; tail -8 "$3/{}"; exit 1; }' - "$length" "$script" "$out" "$dir" "$lib"
cat "$out"/* | tr -d '\0' | awk '
  /steps compared in/ { n++; c += $5; sub(/.*in [0-9]+s \(/, ""); m += $1; s += $4; u += $7 }
  match($0, /[0-9]+ device accesses/) { d += substr($0, RSTART, RLENGTH) }
  /known differences$/ { k += $(NF-2) }
  /^ +[0-9]+ (cause|interrupt) / { t = $1; $1 = ""; traps[$0] += t }
  /all agree$/ { ok++ }
  END {
    printf "%d of %d windows agree: %d steps (%d in M, %d in S, %d in U), %d device accesses and %d known differences set aside\n", ok, n, c, m, s, u, d, k
    for (t in traps) printf "%9d%s\n", traps[t], t
  }'
rm -r "$out"
