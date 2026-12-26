#!/usr/bin/env bash
# Builds the sets of programs that go on read-only disks, purecap, with the compiler
# and the sysroot of build-cheri.sh. See docs/userland.md.
#
#   target/cheri/sets/NAME         the files of a set, as in /usr
#   target/cheri/disks/NAME.img    the same as an EROFS image
#   target/cheri/disks/index.json  and *.gz, the pieces that the page fetches
#
# base: bash, GNU coreutils, make and other usual tools, and accounts: doas and shadow
# tools: vim, tmux and git
# dev: clang, lld and the rest, running in the guest, with headers and libraries
# gdb: gdb, and a program to try it on
#
# Steps: base; accounts; tools; cxx, the C++ libraries; gdb; compiler, clang for the guest, which
# takes about as long to build as the cross compiler; dev; disks. linux/sets/STEP.sh has each.
#
# Needs what build-cheri.sh needs and has made, bison, ncurses' tic and infocmp, mkfs.erofs and
# node.
# Usage: scripts/build-sets.sh [base|accounts|tools|cxx|gdb|compiler|dev|disks]...  (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."
for step in ${*:-base accounts tools cxx gdb compiler dev disks}; do
  echo "== $step"
  bash linux/sets/step.sh "$step"
done
