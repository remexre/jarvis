#!/usr/bin/env bash
# Builds a purecap Linux for jarvis: RV32Y, 64-bit capabilities (RV32LYA), the
# il32pc64 ABI in the kernel and in user space. See docs/cheri-linux.md.
#
#   target/cheri/llvm/bin          clang and lld with RVY, + linux/cheri/llvm.patch
#                                  (about an hour on 4 cores)
#   target/cheri/fw_dynamic.bin    OpenSBI 1.7 + linux/cheri/opensbi.patch
#   target/cheri/Image             CHERI Linux 7.1 + linux/cheri/linux.patch
#                                  and linux/js/linux.patch, the drivers of /dev/js
#                                  and /page, linux/js/hvc.patch, a cheaper console,
#                                  linux/files/linux.patch, fixes for 9p,
#                                  linux/gdb/linux.patch, for debuggers, and
#                                  linux/cheri/exec.patch, faster starts of programs
#   target/cheri/rootfs.cpio       BusyBox, linux/cheri/{abitest,malloctest}.c, linux/selftest.c and
#                                  linux/js and linux/files, on musl + linux/cheri/musl.patch
#
# Sources are pinned commits of the CHERI Alliance's trees, fetched with git;
# OpenSBI is upstream's 1.7, as in build-linux.sh.
#
# Needs what build-linux.sh needs, but not clang and lld, and git, cmake, ninja,
# patch and a C++ compiler.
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

# checkout NAME REPO COMMIT [PATCH]...: a tree at COMMIT with the PATCHes applied.
# A new commit or patch starts over from a clean tree.
checkout() {
  local dir=$src/$1 repo=$2 commit=$3 want p
  shift 3
  want="$commit $(cat /dev/null "$@" | sha256sum)"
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
  for p; do git -C "$dir" apply --whitespace=nowarn "$root/$p"; done
  echo "$want" >"$dir/.ok"
}

# Run a command with its output in a log, and show the end of it on failure.
quiet() {
  local log=$OUT/$1.log
  shift
  "$@" >>"$log" 2>&1 || { tail -30 "$log" >&2; echo "failed: $* (see $log)" >&2; return 1; }
}

# Every option that $1 asks for must have survived into $2.
check_config() {
  local dropped
  dropped=$(grep '^CONFIG_' "$1" | grep -vxFf "$2" || true)
  if [ -n "$dropped" ]; then echo "$1: kconfig dropped:"$'\n'"$dropped" >&2; return 1; fi
}

toolchain() {
  if [ -n "${CHERI_LLVM:-}" ]; then echo "using $CHERI_LLVM"; return; fi
  : >"$OUT/toolchain.log"
  checkout llvm CHERI-Alliance/llvm-project "$llvm_commit" linux/cheri/llvm.patch
  quiet toolchain cmake -G Ninja -S "$src/llvm/llvm" -B "$OUT/llvm" \
    -DCMAKE_BUILD_TYPE=Release -DLLVM_ENABLE_PROJECTS="clang;lld" \
    -DLLVM_TARGETS_TO_BUILD=RISCV -DLLVM_DEFAULT_TARGET_TRIPLE=riscv32-unknown-linux-musl \
    -DLLVM_ENABLE_ASSERTIONS=ON \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF
  quiet toolchain ninja -C "$OUT/llvm" clang lld llvm-ar llvm-ranlib llvm-nm llvm-objcopy \
    llvm-objdump llvm-readelf llvm-strip
}

firmware() {
  : >"$OUT/firmware.log"
  local want file=$OUT/dl/opensbi_1.7.orig.tar.gz
  want=$(sha256sum <linux/cheri/opensbi.patch)
  if [ "$(cat "$src/opensbi/.ok" 2>/dev/null)" != "$want" ]; then
    mkdir -p "$OUT/dl"
    if [ ! -e "$file" ]; then
      curl -fL --no-progress-meter -o "$file.part" \
        http://archive.ubuntu.com/ubuntu/pool/main/o/opensbi/opensbi_1.7.orig.tar.gz
      mv "$file.part" "$file"
    fi
    echo "2cf856a4e5e2e052948ddb54ba48232b1f698b7f52e0374fc7d17d51e8c8f7ce  $file" |
      sha256sum --check --quiet
    rm -rf "${src:?}/opensbi" "$OUT/opensbi"
    mkdir -p "$src/opensbi"
    tar -C "$src/opensbi" --strip-components=1 -xf "$file"
    quiet firmware patch -d "$src/opensbi" -p1 -i "$root/linux/cheri/opensbi.patch"
    echo "$want" >"$src/opensbi/.ok"
  fi
  # OpenSBI itself is plain RV32IMAC. The patch turns CHERI on for the assembly
  # that needs it.
  quiet firmware make -C "$src/opensbi" -j"$jobs" O="$OUT/opensbi" LLVM="$bin/" PLATFORM=generic \
    PLATFORM_RISCV_XLEN=32 PLATFORM_RISCV_ISA=rv32imac_zicsr_zifencei PLATFORM_RISCV_ABI=ilp32 \
    FW_PIC=n FW_JUMP=n FW_PAYLOAD=n
  cp "$OUT/opensbi/platform/generic/firmware/fw_dynamic.bin" "$OUT/"
}

kernel_make() {
  make -C "$src/linux" ARCH=riscv LLVM="$bin/" O="$OUT/kernel" \
    HOSTCC=cc HOSTCXX=c++ HOSTLD=ld HOSTAR=ar \
    KBUILD_BUILD_TIMESTAMP=2026-12-25 KBUILD_BUILD_USER=jarvis KBUILD_BUILD_HOST=jarvis "$@"
}
fetch_linux() { checkout linux CHERI-Alliance/linux "$linux_commit" \
  linux/{cheri,js}/linux.patch linux/js/hvc.patch linux/{files,gdb}/linux.patch linux/cheri/exec.patch; }
kernel() {
  : >"$OUT/kernel.log"
  fetch_linux
  cat linux/jarvis.config linux/cheri/jarvis-cheri.config linux/js/js.config >"$OUT/kconfig"
  quiet kernel kernel_make KCONFIG_ALLCONFIG="$OUT/kconfig" allnoconfig
  check_config "$OUT/kconfig" "$OUT/kernel/.config"
  quiet kernel kernel_make -j"$jobs" Image
  cp "$OUT/kernel/arch/riscv/boot/Image" "$OUT/"
}

sysroot() {
  local sys=$OUT/sysroot want
  want=$(cat linux/cheri/{musl,linux,llvm}.patch | sha256sum)
  if [ "$(cat "$sys/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  checkout musl CHERI-Alliance/musl "$musl_commit" linux/cheri/musl.patch
  fetch_linux
  rm -rf "$sys" "$OUT/musl"
  mkdir -p "$sys/lib" "$sys/include" "$OUT/musl"
  local cheri_h
  cheri_h=$("$bin/clang" -print-resource-dir)/include
  checkout llvm CHERI-Alliance/llvm-project "$llvm_commit" linux/cheri/llvm.patch
  AR="$bin/llvm-ar" quiet rootfs scripts/build-builtins.sh "$src/llvm/compiler-rt" \
    "$sys/lib/libclang_rt.builtins.a" \
    "$bin/clang" --target=riscv32-unknown-linux-musl "${march[@]}" -mno-relax
  quiet rootfs env -C "$OUT/musl" "$src/musl/configure" --target=riscv32 --prefix="$sys" \
    --disable-shared --enable-caprelocs CC="$bin/clang" \
    CFLAGS="--target=riscv32-unknown-linux-musl ${march[*]} -mno-relax -O2 -isystem $cheri_h" \
    LIBCC="$sys/lib/libclang_rt.builtins.a" AR="$bin/llvm-ar" RANLIB="$bin/llvm-ranlib"
  quiet rootfs make -C "$OUT/musl" -j"$jobs" install
  quiet rootfs kernel_make O="$OUT/headers" INSTALL_HDR_PATH="$OUT/headers/usr" headers_install
  cp -r "$OUT/headers/usr/include/." "$sys/include/"
  cat >"$sys/cc" <<END
#!/bin/sh
# clang for purecap programs on musl. It links static ones. This clang leaves
# alloca(n) without a tag if no bounds can express n, so round n up.
flags="--target=riscv32-unknown-linux-musl ${march[*]} -mno-relax -fuse-ld=lld
  -D__builtin_alloca(n)=__builtin_alloca(__builtin_cheri_round_representable_length(n))
  -Wno-unused-command-line-argument -nostdinc -isystem $sys/include -isystem $cheri_h"
for a; do
  case \$a in -c|-S|-E|-M|-MM|-r|-nostdlib|-Wl,-r) exec $bin/clang \$flags "\$@";; esac
done
exec $bin/clang \$flags -static -nostdlib $sys/lib/crt1.o $sys/lib/crti.o "\$@" \\
  -L$sys/lib -Wl,--start-group -lc $sys/lib/libclang_rt.builtins.a -Wl,--end-group $sys/lib/crtn.o
END
  chmod +x "$sys/cc"
  echo "$want" >"$sys/.ok"
}

rootfs() {
  : >"$OUT/rootfs.log"
  sysroot
  checkout busybox CHERI-Alliance/busybox "$busybox_commit"
  sed -i 's|&& /bin/pwd)|\&\& pwd)|' "$src/busybox/Makefile"   # NixOS has no /bin/pwd
  mkdir -p "$OUT/bb"
  local mk=(make -C "$src/busybox" O="$OUT/bb" ARCH=riscv CC="$OUT/sysroot/cc" HOSTCC=cc
    AR="$bin/llvm-ar" NM="$bin/llvm-nm" STRIP="$bin/llvm-strip" OBJCOPY="$bin/llvm-objcopy"
    OBJDUMP="$bin/llvm-objdump" KCONFIG_NOTIMESTAMP=1 SOURCE_DATE_EPOCH=1)
  # As in build-linux.sh.
  quiet rootfs "${mk[@]}" allnoconfig
  local merged=$OUT/bb/.config.new
  grep -vxFf <(sed -n 's/^\(CONFIG_[A-Z0-9_]*\)=.*/# \1 is not set/p' linux/busybox.config) \
    "$OUT/bb/.config" | grep -vE '^CONFIG_(FEATURE_EDITING_|FEATURE_COPYBUF|EXTRA_CFLAGS)' >"$merged"
  grep '^CONFIG_' linux/busybox.config >>"$merged"
  mv "$merged" "$OUT/bb/.config"
  quiet rootfs bash -c 'yes "" | "$@"' - "${mk[@]}" oldconfig
  check_config linux/busybox.config "$OUT/bb/.config"
  quiet rootfs "${mk[@]}" -j"$jobs" busybox
  cp "$OUT/bb/busybox" "$OUT/"
  local p
  for p in linux/selftest.c linux/cheri/{abitest,malloctest,layout}.c linux/js/{js,page,pageexec,replay,bench}.c linux/files/filetest.c; do
    quiet rootfs "$OUT/sysroot/cc" -O2 -Wall -Wno-cheri-capability-misuse -o "$OUT/$(basename "$p" .c)" "$p"
  done
  cc -O2 -o "$OUT/gen_init_cpio" "$src/linux/usr/gen_init_cpio.c"
  "$OUT/gen_init_cpio" -t 1 <(cat linux/rootfs.list linux/{cheri,js,files,checks}/rootfs.list) >"$OUT/rootfs.cpio"
}

for step in "${@:-toolchain firmware kernel rootfs}"; do
  for s in $step; do
    echo "== $s"
    "$s"
  done
done
ls -l "$OUT"/{fw_dynamic.bin,Image,rootfs.cpio} 2>/dev/null || true
