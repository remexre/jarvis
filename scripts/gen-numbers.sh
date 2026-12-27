#!/usr/bin/env bash
# Writes web/jarvis/numbers.js from the headers of the guest's C library, after
# scripts/build-cheri.sh has fetched it.
set -euo pipefail
cd "$(dirname "$0")/.."
musl=target/cheri/src/musl/arch
{
  echo "// Written by scripts/gen-numbers.sh from musl's headers for riscv32. Do not edit."
  echo "export const SYSCALLS = {"
  sed -n 's/^#define __NR_\([a-z0-9_]*\)[ \t]*\([0-9]*\)$/  \1: \2,/p' "$musl/riscv32/bits/syscall.h.in"
  echo "};"
  echo "export const ERRORS = {"
  sed -n 's/^#define \(E[A-Z0-9]*\)[ \t]*\([0-9]*\)$/  \1: \2,/p' "$musl/generic/bits/errno.h"
  echo "  ERESERVATION: 192,"
  echo "};"
  echo "export const SIGNALS = {"
  sed -n 's/^#define \(SIG[A-Z0-9]*\)[ \t]*\([0-9]*\)$/  \1: \2,/p' "$musl/riscv32/bits/signal.h"
  echo "};"
} >web/jarvis/numbers.js
