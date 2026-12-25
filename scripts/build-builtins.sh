#!/usr/bin/env bash
# Builds compiler-rt's builtins without its CMake: soft floating point, up to the
# 128-bit long double, and 64-bit arithmetic. build-linux.sh and build-cheri.sh
# use it.
#
#   [AR=llvm-ar] scripts/build-builtins.sh COMPILER_RT ARCHIVE CLANG [FLAG]...
set -euo pipefail
rt=$1/lib/builtins archive=$2
shift 2
headers=$("$1" -print-resource-dir)/include
obj=$(mktemp -d)
trap 'rm -r "$obj"' EXIT
sed -n '/^set(GENERIC_SOURCES/,/^)/p; /^set(GENERIC_TF_SOURCES/,/^)/p' "$rt/CMakeLists.txt" |
  grep -o '[a-z0-9_]*\.c' | sort -u |
  grep -vE '^(emutls|enable_execute_stack|eprintf|clear_cache|gcc_personality_v0|atomic|os_version|trampoline|cpu_model)' |
  xargs -P"$(nproc)" -I{} "$@" -O2 -ffreestanding -fforce-enable-int128 -fvisibility=hidden -fPIC -w \
    -nostdinc -isystem "$headers" -c "$rt/{}" -o "$obj/{}.o"
rm -f "$archive"
"${AR:-llvm-ar}" rcs "$archive" "$obj"/*.o
