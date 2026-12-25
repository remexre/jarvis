#!/usr/bin/env bash
# Builds the sets of programs that go on read-only disks, purecap, with the compiler
# and the sysroot of build-cheri.sh. See docs/userland.md.
#
#   target/cheri/sets/NAME         the files of a set, as in /usr
#   target/cheri/disks/NAME.img    the same as an EROFS image
#   target/cheri/disks/index.json  and *.gz, the pieces that the page fetches
#
# base: bash, GNU coreutils, make and other usual tools
# dev: clang, lld and the rest, running in the guest, with headers and libraries
#
# Needs what build-cheri.sh needs, mkfs.erofs and node.
# Usage: scripts/build-sets.sh [base|runtimes|compiler|dev|disks]...  (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
OUT=$root/target/cheri
src=$OUT/src
sets=$OUT/sets
work=$OUT/sets-build
jobs=$(nproc)
bin=${CHERI_LLVM:-$OUT/llvm/bin}      # as in build-cheri.sh
sys=$OUT/sysroot
triple=riscv32-unknown-linux-musl
mkdir -p "$OUT/dl" "$sets" "$work"

# fetch NAME SHA256 PATH: unpack a tarball from the Ubuntu archive's pool into
# $src/NAME, once, and apply linux/sets/NAME.patch if there is one.
fetch() {
  local name=$1 sum=$2 path=$3 patch=$root/linux/sets/$1.patch want
  local file=$OUT/dl/${path##*/}
  want="$sum $(cat /dev/null $([ ! -e "$patch" ] || echo "$patch") | sha256sum)"
  if [ "$(cat "$src/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  if [ ! -e "$file" ]; then
    curl -fL --no-progress-meter "http://archive.ubuntu.com/ubuntu/pool/$path" -o "$file.part"
    mv "$file.part" "$file"
  fi
  echo "$sum  $file" | sha256sum --check --quiet
  rm -rf "${src:?}/$name" "${work:?}/$name"
  mkdir -p "$src/$name"
  tar -C "$src/$name" --strip-components=1 -xf "$file"
  if [ -e "$patch" ]; then patch -d "$src/$name" -p1 -s -i "$patch"; fi
  echo "$want" >"$src/$name/.ok"
}

# Run a command with its output in a log, and show the end of it on failure.
quiet() {
  local log=$work/$1.log
  shift
  "$@" >>"$log" 2>&1 || { tail -30 "$log" >&2; echo "failed: $* (see $log)" >&2; return 1; }
}

# gnu NAME [OPTION]...: configure, make and install a package into set base.
gnu() {
  local name=$1
  shift
  if [ -e "$work/$name/.done" ] && [ "$work/$name/.done" -nt "$src/$name/.ok" ] &&
     [ "$work/$name/.done" -nt "$sys/.ok" ]; then return; fi
  echo "   $name"
  rm -rf "${work:?}/$name"
  mkdir -p "$work/$name"
  : >"$work/$name.log"
  # Cross compiling, configure cannot run anything. It guesses well for musl.
  quiet "$name" env -C "$work/$name" FORCE_UNSAFE_CONFIGURE=1 "$src/$name/configure" \
    --build=x86_64-pc-linux-gnu --host="$triple" --prefix=/usr --disable-nls \
    CC="$sys/cc" AR="$bin/llvm-ar" RANLIB="$bin/llvm-ranlib" STRIP="$bin/llvm-strip" \
    CFLAGS="-O2 -Wno-cheri-capability-misuse" "$@"
  quiet "$name" make -C "$work/$name" -j"$jobs" MAKEINFO=true
  quiet "$name" make -C "$work/$name" DESTDIR="$work/$name/root" MAKEINFO=true install
  touch "$work/$name/.done"
}
