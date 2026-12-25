#!/usr/bin/env bash
# Builds the Sail RISC-V CHERI model as shared libraries for crates/cosim:
#
#   target/sail/stock.so    the pinned upstream model, unmodified
#   target/sail/profile.so  patched to match docs/isa-profile.md: no-zylg.patch
#                           removes Zylg, and follow-draft.patch changes the
#                           three places where the profile parts from the model
#   target/sail/purecap.so  the same with no-zyhybrid.patch on top: a hart that
#                           only has capability mode
#
# Needs: git, curl, cmake, ninja, g++, GMP headers, z3, device-tree-compiler.
# Set SAIL_RISCV to reuse a checkout, and SAIL to reuse a Sail 0.19.1 install.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
work=$root/target/sail
src=$root/crates/cosim/sail
rev=f76bb1985d22a779e1131002617d06ddb9cbee3b
sail_url=https://github.com/rems-project/sail/releases/download/0.19.1-linux-binary/sail.tar.gz
mkdir -p "$work"

if [ -z "${SAIL:-}" ]; then
  SAIL=$work/sail
  if [ ! -x "$SAIL/bin/sail" ]; then
    curl -fL "$sail_url" -o "$work/sail.tar.gz"
    tar -C "$work" -xzf "$work/sail.tar.gz"
  fi
fi
export PATH=$SAIL/bin:$PATH

# The model's source, unless every tree that we want is there already.
checkout() {
  if [ -z "${SAIL_RISCV:-}" ]; then
    SAIL_RISCV=$work/sail-riscv
    if [ ! -d "$SAIL_RISCV" ]; then
      git clone https://github.com/CHERI-Alliance/sail-riscv "$SAIL_RISCV"
    fi
  fi
  git -C "$SAIL_RISCV" cat-file -e "$rev^{commit}"
}

build() {
  local name=$1
  shift
  local tree=$work/$name-src out=$work/$name-build
  if [ ! -d "$tree" ]; then
    checkout
    git clone --quiet --shared --no-checkout "$SAIL_RISCV" "$tree"
    git -C "$tree" checkout --quiet "$rev"
    for patch in "$@"; do git -C "$tree" apply "$src/$patch"; done
  fi
  cmake -S "$tree" -B "$out" -G Ninja -DCMAKE_BUILD_TYPE=RelWithDebInfo \
    -DDOWNLOAD_GMP=FALSE >"$work/$name-cmake.log"
  cmake --build "$out" --target generated_sail_riscv_model >"$work/$name-gen.log"

  local lib=$SAIL/share/sail/lib
  local inc=(-I"$lib" -I"$out" -I"$tree/c_emulator")
  local obj=$work/$name-obj
  mkdir -p "$obj"
  gcc -O2 -fPIC -w "${inc[@]}" -c "$out/sail_riscv_model.c" -o "$obj/model.o" &
  local model=$!
  for f in sail rts sail_failure sail_config cJSON elf; do
    if [ -f "$lib/$f.c" ]; then gcc -O2 -fPIC -w "${inc[@]}" -c "$lib/$f.c" -o "$obj/$f.o"; fi
  done
  gcc -O2 -fPIC -w "${inc[@]}" -c "$tree/handwritten_support/c_emulator_fix.c" -o "$obj/fix.o"
  g++ -std=c++17 -O2 -fPIC -w "${inc[@]}" -c "$src/platform.cpp" -o "$obj/platform.o"
  g++ -std=c++17 -O2 -fPIC -w "${inc[@]}" -c "$src/oracle.cpp" -o "$obj/oracle.o"
  wait "$model"
  # The softfloat glue stays undefined: the profile has no floating point, and
  # lazy binding never needs it. Some distributions turn that off by default.
  g++ -shared -Wl,-z,lazy -o "$work/$name.so" "$obj"/*.o -lgmp -lz -lm
}

case "${1:-stock}" in
  stock) build stock ;;
  profile) build profile no-zylg.patch follow-draft.patch ;;
  purecap) build purecap no-zylg.patch follow-draft.patch no-zyhybrid.patch ;;
  *) echo "usage: $0 stock|profile|purecap" >&2; exit 2 ;;
esac
