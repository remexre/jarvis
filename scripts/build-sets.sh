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

base() {
  fetch ncurses 37a12a0f8ae2605012c9a164dd286b0cfa02b51b5055836d09eb3d597fc351b1 \
    main/n/ncurses/ncurses_6.4+20240113.orig.tar.gz
  fetch bash ec21ab4efd6bd7a6e2802fbda622b81bfc43a8095d721234d4bf075797683014 \
    main/b/bash/bash_5.2.21.orig.tar.xz
  fetch coreutils ea613a4cf44612326e917201bbbcdfbd301de21ffc3b59b6e5c07e040b275e52 \
    main/c/coreutils/coreutils_9.4.orig.tar.xz
  fetch make 3b16b00ea1079af9f8096bbc71ff7cc00c249fc6a862003da3c42308a0adb0fe \
    main/m/make-dfsg/make-dfsg_4.4.1.orig.tar.xz
  fetch findutils a2bfb8c09d436770edc59f50fa483e785b161a3b7b9d547573cb08065fd462fe \
    main/f/findutils/findutils_4.9.0.orig.tar.xz
  fetch diffutils 90e5e93cc724e4ebe12ede80df1634063c7a855692685919bfe60b556c9bd09e \
    main/d/diffutils/diffutils_3.10.orig.tar.xz
  fetch patch ac610bda97abe0d9f6b7c963255a11dcb196c25e337c61f94e4778d632f1d8fd \
    main/p/patch/patch_2.7.6.orig.tar.xz
  fetch sed 6e226b732e1cd739464ad6862bd1a1aba42d7982922da7a53519631d24975181 \
    main/s/sed/sed_4.9.orig.tar.xz
  fetch grep 1db2aedde89d0dea42b16d9528f894c8d15dae4e190b59aecc78f5a951276eab \
    main/g/grep/grep_3.11.orig.tar.xz
  fetch gawk 2337a0283b180ec1b9c727973a34781c6478b3ae9bcbdcca0a4dc49861d75a65 \
    main/g/gawk/gawk_5.2.1.orig.tar.xz
  fetch less 6aadf54be8bf57d0e2999a3c5d67b1de63808bb90deb8f77b028eafae3a08e10 \
    main/l/less/less_590.orig.tar.gz
  fetch vim abe876bb18554bb1eb69d23eaabe89caabeef182737e9e8bfa4cc298dee061df \
    main/v/vim/vim_9.1.0016.orig.tar.gz

  gnu ncurses --without-cxx --without-cxx-binding --without-ada --without-manpages \
    --without-tests --without-debug --without-progs --enable-widec --disable-db-install \
    --with-fallbacks=xterm-256color,xterm,vt100,vt220,linux,screen-256color,tmux-256color
}

# libc++, libc++abi, libunwind and libatomic (which has the 64-bit atomics), static,
# into the sysroot; and `c++` beside `cc`.
runtimes() {
  local want
  want=$(cat "$sys/.ok" scripts/build-sets.sh | sha256sum)
  if [ "$(cat "$sys/.runtimes" 2>/dev/null)" = "$want" ]; then return; fi
  : >"$work/runtimes.log"
  rm -rf "$work/runtimes"
  quiet runtimes cmake -G Ninja -S "$src/llvm-guest/runtimes" -B "$work/runtimes" \
    -DLLVM_ENABLE_RUNTIMES="libunwind;libcxxabi;libcxx" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=riscv32 -DCMAKE_INSTALL_PREFIX="$sys" \
    -DCMAKE_C_COMPILER="$sys/cc" -DCMAKE_CXX_COMPILER="$sys/cc" -DCMAKE_ASM_COMPILER="$sys/cc" \
    -DCMAKE_AR="$bin/llvm-ar" -DCMAKE_RANLIB="$bin/llvm-ranlib" -DCMAKE_NM="$bin/llvm-nm" \
    -DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY -DCMAKE_CXX_COMPILER_WORKS=ON \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_DOCS=OFF \
    -DLIBUNWIND_ENABLE_SHARED=OFF -DLIBUNWIND_INCLUDE_TESTS=OFF -DLIBUNWIND_USE_COMPILER_RT=ON \
    -DLIBCXXABI_ENABLE_SHARED=OFF -DLIBCXXABI_INCLUDE_TESTS=OFF -DLIBCXXABI_USE_LLVM_UNWINDER=ON \
    -DLIBCXXABI_USE_COMPILER_RT=ON \
    -DLIBCXX_ENABLE_SHARED=OFF -DLIBCXX_INCLUDE_TESTS=OFF -DLIBCXX_INCLUDE_BENCHMARKS=OFF \
    -DLIBCXX_HAS_MUSL_LIBC=ON -DLIBCXX_USE_COMPILER_RT=ON -DLIBCXX_CXX_ABI=libcxxabi
  quiet runtimes ninja -C "$work/runtimes" install
  quiet runtimes "$sys/cc" -O2 -c "$src/llvm-guest/compiler-rt/lib/builtins/atomic.c" -o "$work/atomic.o"
  rm -f "$sys/lib/libatomic.a"
  "$bin/llvm-ar" rcs "$sys/lib/libatomic.a" "$work/atomic.o"
  sed -e 's|^flags="|&--driver-mode=g++ -nostdinc++ -isystem '"$sys"'/include/c++/v1 |' \
    -e 's|--start-group -lc |--start-group -lc++ -lc++abi -lunwind -lc |' \
    -e 's|^# clang|# clang++|' "$sys/cc" >"$sys/c++"
  chmod +x "$sys/c++"
  echo "$want" >"$sys/.runtimes"
}

# clang, lld and binutils as one program that runs in the guest. The build takes about
# as long as that of the cross compiler.
compiler() {
  : >"$work/compiler.log"
  local off=() o
  for o in LLVM_ENABLE_{ASSERTIONS,BACKTRACES,CRASH_OVERRIDES,LIBEDIT,LIBXML2,LIBPFM,PIC,PLUGINS,THREADS,UNWIND_TABLES,ZLIB,ZSTD} \
    LLVM_INCLUDE_{TESTS,BENCHMARKS,EXAMPLES,DOCS,UTILS} CLANG_ENABLE_{STATIC_ANALYZER,OBJC_REWRITER,LIBXML2} \
    CLANG_INCLUDE_TESTS CLANG_PLUGIN_SUPPORT CLANG_BUILD_EXAMPLES; do off+=("-D$o=OFF"); done
  quiet compiler cmake -G Ninja -S "$src/llvm-guest/llvm" -B "$work/compiler" "${off[@]}" \
    -DCMAKE_BUILD_TYPE=Release -DLLVM_ENABLE_PROJECTS="clang;lld" -DLLVM_TARGETS_TO_BUILD=RISCV \
    -DLLVM_DEFAULT_TARGET_TRIPLE="$triple" -DLLVM_HOST_TRIPLE="$triple" -DLLVM_TOOL_LLVM_DRIVER_BUILD=ON \
    -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=riscv32 -DUNIX=1 \
    -DCMAKE_C_COMPILER="$sys/cc" -DCMAKE_CXX_COMPILER="$sys/c++" -DCMAKE_ASM_COMPILER="$sys/cc" \
    -DCMAKE_AR="$bin/llvm-ar" -DCMAKE_RANLIB="$bin/llvm-ranlib" -DCMAKE_NM="$bin/llvm-nm" \
    -DLLVM_NATIVE_TOOL_DIR="$bin" -DLLVM_TABLEGEN="$bin/llvm-tblgen" -DCLANG_TABLEGEN="$bin/clang-tblgen" \
    -DCLANG_DEFAULT_LINKER=lld -DCLANG_DEFAULT_RTLIB=compiler-rt -DCLANG_DEFAULT_UNWINDLIB=libunwind \
    -DCLANG_DEFAULT_CXX_STDLIB=libc++ -DCMAKE_INSTALL_PREFIX=/usr
  quiet compiler ninja -C "$work/compiler" llvm-driver
}
dev() { :; }
disks() { :; }

for step in "${@:-base runtimes compiler dev disks}"; do
  for s in $step; do
    echo "== $s"
    "$s"
  done
done
