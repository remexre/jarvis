#!/usr/bin/env bash
# Runs one step of scripts/build-sets.sh, which see. Each is a function of its name, in a
# file of its name. The Nix package of a step depends on that file and on this one, and
# clang for the guest takes an hour, so what only some steps need does not belong here.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
OUT=${OUT:-$root/target/cheri}
src=$OUT/src
sets=$OUT/sets
work=$OUT/sets-build
jobs=${NIX_BUILD_CORES:-$(nproc)}
bin=${CHERI_LLVM:-$OUT/llvm/bin}      # as in build-cheri.sh
sys=$OUT/sysroot
cxx=${CXX_PREFIX:-$OUT/cxx}
guest=${LLVM_GUEST:-$src/llvm-guest}
triple=riscv32-unknown-linux-musl
mkdir -p "$OUT/dl" "$src" "$sets" "$work"

# Run a command with its output in a log, and show the end of it on failure.
quiet() {
  local log=$work/$1.log
  shift
  "$@" >>"$log" 2>&1 || { tail -30 "$log" >&2; echo "failed: $* (see $log)" >&2; return 1; }
}

. "linux/sets/$1.sh"
"$1"
