#!/usr/bin/env bash
# Makes what the guest's clang is compiled with: llvm.prof.xz, which says which parts of clang run
# how often when it works in the guest, and then llvm.order.xz, its functions in the order in
# which to put them. See docs/speed.md.
#
#   nix build .#guest-llvm-prof && cp --no-preserve=mode result/* pkgs/llvm/
#   nix build .#guest-llvm-order && cp --no-preserve=mode result/* pkgs/llvm/
#
# `prof` compiles clang another time, with a list of where in the program each block of its
# source ended up. That one then compiles pkgs/llvm/pgo/ and some of musl in the emulator,
# which counts every instruction, so there is nothing random about it. It takes about an
# hour, nearly all of it for clang, and is only worth it after a change to pkgs/llvm/llvm.patch
# or the version of LLVM. An old profile does no harm: clang ignores what it says about
# functions that have changed since.
#
# `order` does the same with the guest's clang as it is, in a few minutes, so that comes after
# clang has been compiled with that profile: which functions are left on their own depends on
# it. Then clang has to be compiled, or at least linked, once more.
#
# pgo.nix is what runs this, with
#   DIR         images with the disks base and dev
#   MUSL        musl's source
#   CLANG       the clang with that list, or the guest's with its symbols
#   CHERI_LLVM  the directory of the cross compiler, and PROFILER, the program that counts
# Usage: pgo.sh prof|order OUT
set -euo pipefail
export LC_ALL=C
what=$1 out=$2 here=$(dirname "$0")
case $what in
  prof) option=--probes ;;
  order) option=--called ;;
  *) echo "prof or order?" >&2; exit 1 ;;
esac
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

# A disk that goes on top of the others.
mkdir -p "$t"/disk/{bin,pgo/musl}
"$CHERI_LLVM/llvm-strip" -o "$t/disk/bin/llvm" "$CLANG"
cp "$here"/pgo/* "$t/disk/pgo/"
(cd "$MUSL" && cp -r --parents --no-preserve=mode arch/{riscv32,generic} src/{include,internal} include \
  src/regex/{tre.h,reg{comp,exec}.c} src/stdio/vfscanf.c src/network/inet_pton.c src/math/{lgamma_r,fmal}.c src/stdlib/strtod.c \
  src/time/{time_impl.h,__tz.c} src/crypt/crypt_{md5,sha512}.c src/misc/wordexp.c "$t/disk/pgo/musl")
chmod -R u=rwX,go=rX "$t/disk"
mkfs.erofs -T1 --all-root --quiet "$t/0pgo.img" "$t/disk"

parts=(start compile link hello c tools musl musl1 musl0 cc)
pids=()
for p in "${parts[@]}"; do
  printf 'cc --version\nbash /usr/pgo/train.sh %s\nexit\n' "$p" >"$t/$p.txt"
  "$PROFILER" "$DIR" "$t/$p.txt" --elf "$CLANG" --disk "$t/0pgo.img" \
    $option "$t/$p.out" >"$t/$p.log" 2>&1 &
  pids+=($!)
done
for i in "${!parts[@]}"; do
  wait "${pids[i]}" && grep -a "^trained" "$t/${parts[i]}.log" || { tail -30 "$t/${parts[i]}.log"; exit 1; }
done
if [ $what = prof ]; then
  llvm-profdata merge --sample --text -o "$t/all" "$t"/*.out
  # Two digits of each number will do, and compress better.
  awk 'function two(n, m) { for (m = 1; n >= 100 * m; m *= 10); return int(n / m + 0.5) * m }
    /^[^ ]/ { n = split($0, a, ":"); h = ":" two(a[n - 1]) ":" two(a[n]); sub(/:[0-9]+:[0-9]+$/, h) }
    /^ [^!]*: [0-9]+$/ { n = $NF; sub(/[0-9]+$/, two(n)) }
    { print }' "$t/all" | xz -T1 -9e >"$out/llvm.prof.xz"
else
  # First what every part has called, then what the next one adds, and so on. So whoever starts
  # clang for something small needs few pages, next to each other. pkgs/clang looks for
  # the line after `hello`, which the linker skips.
  for p in "${parts[@]}"; do
    sort -k1,1nr -k2 "$t/$p.out"
    [ $p != hello ] || echo "0 #ahead"
  done | awk '!seen[$2]++ { print $2 }' | xz -T1 -9e >"$out/llvm.order.xz"
fi
wc -c "$out/llvm.$what.xz"
