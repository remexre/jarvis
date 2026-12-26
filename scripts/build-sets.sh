#!/usr/bin/env bash
# Builds the sets of programs that go on read-only disks, purecap, with the compiler
# and the sysroot of build-cheri.sh. See docs/userland.md.
#
#   target/cheri/sets/NAME         the files of a set, as in /usr
#   target/cheri/man/NAME          their manual pages
#   target/cheri/disks/NAME.img    the same as an EROFS image
#   target/cheri/disks/index.json  and *.gz, the pieces that the page fetches
#
# base: bash, GNU coreutils, make and other usual tools, and accounts: doas and shadow
# tools: vim, tmux and git, and after them mandoc, util-linux, iproute2, curl, sqlite and file
# dev: clang, lld and the rest, running in the guest, with headers and libraries
# man: the manual pages of everything
# gdb: gdb, and a program to try it on
#
# Steps: base; accounts; tools; man; util-linux; iproute2; curl; sqlite; file; cxx, the C++ libraries; gdb; compiler, clang for the guest, which
# takes about as long to build as the cross compiler; dev; disks. linux/sets/STEP.sh has each.
#
# Needs what build-cheri.sh needs and has made, bison, flex, perl, tclsh, zstd, zlib, ncurses' tic and
# infocmp, mkfs.erofs and node.
# Usage: scripts/build-sets.sh [STEP]...  (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."
for step in ${*:-base accounts tools man util-linux iproute2 curl sqlite file cxx gdb compiler dev disks}; do
  echo "== $step"
  bash linux/sets/step.sh "$step"
done
