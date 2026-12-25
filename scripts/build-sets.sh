#!/usr/bin/env bash
# Builds the sets of programs that go on read-only disks, purecap, with the compiler
# and the sysroot of build-cheri.sh. See docs/userland.md.
#
#   target/cheri/sets/NAME         the files of a set, as in /usr
#   target/cheri/disks/NAME.img    the same as an EROFS image
#   target/cheri/disks/index.json  and *.gz, the pieces that the page fetches
#
# base: bash, GNU coreutils, make and other usual tools
# tools: vim, tmux and git
# dev: clang, lld and the rest, running in the guest, with headers and libraries
# gdb: gdb, and a program to try it on
#
# Steps: base; tools; cxx, the C++ libraries; gdb; compiler, clang for the guest, which
# takes about as long to build as the cross compiler; dev; disks. linux/sets/STEP.sh has each.
#
# Needs what build-cheri.sh needs and has made, ncurses' tic and infocmp, mkfs.erofs and
# node.
# Usage: scripts/build-sets.sh [base|tools|cxx|gdb|compiler|dev|disks]...  (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."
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

# Each step is a function of its name in its file, so that the Nix package of one does
# not depend on the others.
for step in ${*:-base tools cxx gdb compiler dev disks}; do
  echo "== $step"
  . "linux/sets/$step.sh"
  "$step"
done
