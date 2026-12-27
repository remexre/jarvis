#!/usr/bin/env bash
# Builds what jarvis boots, from pinned and unpatched upstream sources:
#
#   target/linux/fw_dynamic.bin   OpenSBI 1.7
#   target/linux/Image            Linux 6.17, with linux/jarvis.config
#   target/linux/rootfs.cpio      BusyBox 1.37 and linux/selftest.c, on musl 1.2.5
#
# The tarballs come from the Ubuntu archive, which carries upstream's own, and
# from LLVM's releases.
#
# Needs: clang and lld 15 or later, a C compiler for the host as `cc`, flex,
# bison, bc, perl, rsync, curl, bzip2 and xz. nix/shell.nix has them.
# Usage: scripts/build-linux.sh [firmware|kernel|rootfs]...   (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."

export OUT=$PWD/target/linux
src=$OUT/src
march=(-march=rv32imac -mabi=ilp32)
jobs=$(nproc)
# LLVM=1 would take clang for the kernel's build tools too, but on NixOS a clang
# that can compile for the guest can't compile for the host.
host=(HOSTCC=cc HOSTCXX=c++ HOSTLD=ld HOSTAR=ar)
mkdir -p "$OUT/dl" "$src"

# fetch NAME SHA256 PATH: unpack a tarball into $src/NAME, once. PATH is a URL or
# a path in the Ubuntu archive's pool.
fetch() {
  local name=$1 sum=$2 url=$3
  local file=$OUT/dl/${url##*/}
  case $url in *://*) ;; *) url=http://archive.ubuntu.com/ubuntu/pool/$url ;; esac
  if [ -e "$src/$name/.ok" ]; then return; fi
  if [ ! -e "$file" ]; then
    curl -fL --no-progress-meter "$url" -o "$file.part"
    mv "$file.part" "$file"
  fi
  echo "$sum  $file" | sha256sum --check --quiet
  rm -rf "${src:?}/$name"
  mkdir -p "$src/$name"
  tar -C "$src/$name" --strip-components=1 -xf "$file"
  touch "$src/$name/.ok"
}
fetch_linux() {
  fetch linux a5623ec5af79da8807e1467e43a1888461c7a445fb1e17533fe45f0fdf4394e3 \
    main/l/linux/linux_6.17.0.orig.tar.gz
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
  dropped=$(grep CONFIG_ "$1" | grep -vxFf "$2" || true)
  if [ -n "$dropped" ]; then echo "$1: kconfig dropped:"$'\n'"$dropped" >&2; return 1; fi
}

firmware() {
  : >"$OUT/firmware.log"
  fetch opensbi 2cf856a4e5e2e052948ddb54ba48232b1f698b7f52e0374fc7d17d51e8c8f7ce \
    main/o/opensbi/opensbi_1.7.orig.tar.gz
  quiet firmware make -C "$src/opensbi" -j"$jobs" O="$OUT/opensbi" LLVM=1 PLATFORM=generic \
    PLATFORM_RISCV_XLEN=32 PLATFORM_RISCV_ISA=rv32imac_zicsr_zifencei PLATFORM_RISCV_ABI=ilp32 \
    FW_PIC=n FW_JUMP=n FW_PAYLOAD=n
  cp "$OUT/opensbi/platform/generic/firmware/fw_dynamic.bin" "$OUT/"
}

kernel_make() {
  make -C "$src/linux" ARCH=riscv LLVM=1 O="$OUT/kernel" "${host[@]}" \
    KBUILD_BUILD_TIMESTAMP=2026-12-25 KBUILD_BUILD_USER=jarvis KBUILD_BUILD_HOST=jarvis "$@"
}
kernel() {
  : >"$OUT/kernel.log"
  fetch_linux
  quiet kernel kernel_make KCONFIG_ALLCONFIG="$PWD/linux/jarvis.config" allnoconfig
  check_config linux/jarvis.config "$OUT/kernel/.config"
  quiet kernel kernel_make -j"$jobs" Image
  cp "$OUT/kernel/arch/riscv/boot/Image" "$OUT/"
}

# A sysroot with musl, kernel headers and compiler-rt, laid out for clang's driver.
sysroot() {
  local sys=$OUT/sysroot
  if [ -e "$sys/.ok" ]; then return; fi
  fetch musl a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4 \
    universe/m/musl/musl_1.2.5.orig.tar.gz
  fetch compiler-rt dd54ae21aee1780fac59445b51ebff601ad016b31ac3a7de3b21126fd3ccb229 \
    https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.8/compiler-rt-21.1.8.src.tar.xz
  fetch_linux
  rm -rf "$sys"
  mkdir -p "$sys/lib" "$sys/include" "$OUT/musl"
  local cc="clang --target=riscv32-linux-musl ${march[*]}"
  # clang's driver wants these under libgcc's names.
  # shellcheck disable=SC2086
  quiet rootfs scripts/build-builtins.sh "$src/compiler-rt" "$sys/lib/libgcc.a" $cc
  # Older clangs call this for __builtin___clear_cache. With one hart, fence.i will do.
  echo 'void __clear_cache(void *a, void *b) { __asm__ volatile("fence.i"); }' |
    $cc -O2 -c -x c - -o "$OUT/clear_cache.o"
  llvm-ar rs "$sys/lib/libgcc.a" "$OUT/clear_cache.o"
  llvm-ar rc "$sys/lib/libgcc_eh.a"
  $cc -c -x c /dev/null -o "$sys/lib/crtbeginT.o"
  cp "$sys/lib/crtbeginT.o" "$sys/lib/crtend.o"
  quiet rootfs env -C "$OUT/musl" "$src/musl/configure" --target=riscv32 --prefix="$sys" \
    --syslibdir="$sys/lib" --disable-shared CC="$cc" LIBCC="$sys/lib/libgcc.a" AR=llvm-ar RANLIB=llvm-ranlib
  quiet rootfs make -C "$OUT/musl" -j"$jobs" install
  quiet rootfs make -C "$src/linux" ARCH=riscv LLVM=1 O="$OUT/headers" "${host[@]}" \
    INSTALL_HDR_PATH="$OUT/headers/usr" headers_install
  cp -r "$OUT/headers/usr/include/." "$sys/include/"
  ln -s . "$sys/usr"
  cat >"$sys/cc" <<END
#!/bin/sh
exec clang --target=riscv32-linux-musl ${march[*]} --sysroot=$sys -B$sys/lib -L$sys/lib \\
  -fuse-ld=lld -static -Wno-unused-command-line-argument "\$@"
END
  chmod +x "$sys/cc"
  touch "$sys/.ok"
}
rootfs() {
  : >"$OUT/rootfs.log"
  sysroot
  fetch busybox 3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4 \
    main/b/busybox/busybox_1.37.0.orig.tar.bz2
  # NixOS has no /bin/pwd.
  sed -i 's|&& /bin/pwd)|\&\& pwd)|' "$src/busybox/Makefile"
  mkdir -p "$OUT/bb"
  local mk=(make -C "$src/busybox" O="$OUT/bb" ARCH=riscv CC="$OUT/sysroot/cc" HOSTCC=cc
    AR=llvm-ar NM=llvm-nm STRIP=llvm-strip OBJCOPY=llvm-objcopy OBJDUMP=llvm-objdump
    KCONFIG_NOTIMESTAMP=1 SOURCE_DATE_EPOCH=1)
  # BusyBox's allnoconfig forgets KCONFIG_ALLCONFIG, so add ours afterwards.
  quiet rootfs "${mk[@]}" allnoconfig
  local merged=$OUT/bb/.config.new
  grep -vxFf <(sed -n 's/^\(CONFIG_[A-Z0-9_]*\)=.*/# \1 is not set/p' linux/busybox.config) \
    "$OUT/bb/.config" | grep -vE '^CONFIG_(FEATURE_EDITING_|FEATURE_COPYBUF|EXTRA_CFLAGS)' >"$merged"
  grep '^CONFIG_' linux/busybox.config >>"$merged"
  mv "$merged" "$OUT/bb/.config"
  # Options that only now become visible take their defaults.
  quiet rootfs bash -c 'yes "" | "$@"' - "${mk[@]}" oldconfig
  check_config linux/busybox.config "$OUT/bb/.config"
  quiet rootfs "${mk[@]}" -j"$jobs" busybox
  cp "$OUT/bb/busybox" "$OUT/"
  "$OUT/sysroot/cc" -O2 -Wall -o "$OUT/selftest" linux/selftest.c
  llvm-strip "$OUT/selftest"
  cc -O2 -o "$OUT/gen_init_cpio" "$src/linux/usr/gen_init_cpio.c"
  "$OUT/gen_init_cpio" -t 1 linux/rootfs.list >"$OUT/rootfs.cpio"
}

for step in "${@:-firmware kernel rootfs}"; do
  for s in $step; do
    echo "== $s"
    "$s"
  done
done
ls -l "$OUT"/{fw_dynamic.bin,Image,rootfs.cpio} 2>/dev/null || true
