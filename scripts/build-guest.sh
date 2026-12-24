#!/usr/bin/env bash
# Builds guest/*.{c,S} into target/guest with clang and lld.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/guest
flags="--target=riscv32-unknown-elf -march=rv32imac_zicsr_zifencei -mabi=ilp32 -mcmodel=medany
  -O2 -nostdlib -ffreestanding -fuse-ld=lld -Wl,-T,guest/link.ld -Wl,--no-relax"
# shellcheck disable=SC2086
clang $flags guest/bench.c -o target/guest/bench.elf
# Capability code must not be assembled into integer-mode compressed forms.
# shellcheck disable=SC2086
clang ${flags//imac/ima} guest/purecap.S -o target/guest/purecap.elf
# The same for a hart without Zyhybrid. Run it with `jarvis-run --purecap`.
mkdir -p target/guest/purecap-only
# shellcheck disable=SC2086
clang ${flags//imac/ima} -DPURECAP_ONLY guest/purecap.S -o target/guest/purecap-only/purecap.elf
