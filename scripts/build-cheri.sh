#!/usr/bin/env bash
# Builds a purecap Linux for jarvis: RV32Y, 64-bit capabilities (RV32LYA), the
# il32pc64 ABI in the kernel and in user space. See docs/cheri-linux.md.
#
#   target/cheri/llvm/bin          clang and lld with RVY (about an hour on 4 cores)
#   target/cheri/fw_dynamic.bin    OpenSBI 1.7 + linux/cheri/opensbi.patch
#   target/cheri/Image             CHERI Linux 7.1 + linux/cheri/linux.patch
#   target/cheri/rootfs.cpio       BusyBox and linux/cheri/abitest.c on musl,
#                                  + linux/cheri/{musl,busybox}.patch
#
# Sources are pinned commits of the CHERI Alliance's trees, fetched with git;
# OpenSBI is upstream's 1.7, as in build-linux.sh.
#
# Needs what build-linux.sh needs, and cmake and ninja.
# Usage: scripts/build-cheri.sh [toolchain|firmware|kernel|rootfs]...  (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
export OUT=$root/target/cheri
src=$OUT/src
jobs=$(nproc)
bin=${CHERI_LLVM:-$OUT/llvm/bin}      # set CHERI_LLVM to use a compiler you have
march=(-march=rv32ymac_zyhybrid -mabi=il32pc64)
mkdir -p "$src"

llvm_commit=e439afcfca6fad6f02bc59dc736c52e29152e951
linux_commit=1acbb0573a75ca3ad89af618057053cb80daf691
musl_commit=38bf75bb2efd4756d4c5295a98e62de0bd963390
busybox_commit=33383d196512cb40d8fe4a3bda8793651b5647dc

# checkout NAME REPO COMMIT [PATCH]: a tree at COMMIT with PATCH applied. A new
# commit or patch starts over from a clean tree.
checkout() {
  local dir=$src/$1 repo=$2 commit=$3 patch=${4:-/dev/null} want
  want="$commit $(sha256sum <"$patch")"
  if [ "$(cat "$dir/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  if [ ! -d "$dir/.git" ]; then
    git init -q "$dir"
    git -C "$dir" remote add origin "https://github.com/$repo"
  fi
  if ! git -C "$dir" cat-file -e "$commit" 2>/dev/null; then
    git -C "$dir" fetch -q --depth 1 origin "$commit"
  fi
  git -C "$dir" checkout -q -f "$commit"
  git -C "$dir" clean -qfdx
  if [ "$patch" != /dev/null ]; then git -C "$dir" apply --whitespace=nowarn "$root/$patch"; fi
  echo "$want" >"$dir/.ok"
}

# Run a command with its output in a log, and show the end of it on failure.
quiet() {
  local log=$OUT/$1.log
  shift
  "$@" >>"$log" 2>&1 || { tail -30 "$log" >&2; echo "failed: $* (see $log)" >&2; return 1; }
}

toolchain() {
  if [ -n "${CHERI_LLVM:-}" ]; then echo "using $CHERI_LLVM"; return; fi
  : >"$OUT/toolchain.log"
  checkout llvm CHERI-Alliance/llvm-project "$llvm_commit"
  quiet toolchain cmake -G Ninja -S "$src/llvm/llvm" -B "$OUT/llvm" \
    -DCMAKE_BUILD_TYPE=Release -DLLVM_ENABLE_PROJECTS="clang;lld" \
    -DLLVM_TARGETS_TO_BUILD=RISCV -DLLVM_DEFAULT_TARGET_TRIPLE=riscv32-unknown-linux-musl -DLLVM_ENABLE_ASSERTIONS=ON \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF
  quiet toolchain ninja -C "$OUT/llvm" clang lld llvm-ar llvm-ranlib llvm-nm llvm-objcopy \
    llvm-objdump llvm-readelf llvm-strip
}
