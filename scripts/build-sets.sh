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
# Steps: base; cxx, the C++ libraries; compiler, clang for the guest, which takes about
# as long to build as the cross compiler; dev; disks.
#
# Needs what build-cheri.sh needs and has made, mkfs.erofs and node.
# Usage: scripts/build-sets.sh [base|cxx|compiler|dev|disks]...  (default: all)
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
OUT=${OUT:-$root/target/cheri}
src=$OUT/src
sets=$OUT/sets
work=$OUT/sets-build
jobs=${NIX_BUILD_CORES:-$(nproc)}
bin=${CHERI_LLVM:-$OUT/llvm/bin}      # as in build-cheri.sh
sys=$OUT/sysroot
cxx=${CXX_PREFIX:-$OUT/cxx}
guest=${LLVM_GUEST:-$src/llvm-guest}
triple=riscv32-unknown-linux-musl
mkdir -p "$OUT/dl" "$src" "$sets" "$work"

# unpack NAME: a tarball of linux/sets/sources.list, from the Ubuntu archive's pool, into
# $src/NAME, once.
unpack() {
  local name=$1 sum path file
  read -r _ sum path < <(grep "^$name " linux/sets/sources.list)
  file=$OUT/dl/${path##*/}
  if [ "$(cat "$src/$name/.ok" 2>/dev/null)" = "$sum" ]; then return; fi
  if [ ! -e "$file" ]; then
    curl -fL --no-progress-meter "http://archive.ubuntu.com/ubuntu/pool/$path" -o "$file.part"
    mv "$file.part" "$file"
  fi
  echo "$sum  $file" | sha256sum --check --quiet
  rm -rf "${src:?}/$name" "${work:?}/$name"
  mkdir -p "$src/$name"
  tar -C "$src/$name" --strip-components=1 --no-same-owner -xf "$file"
  # Gnulib's reads whole words, past the end of the string.
  find "$src/$name" -name rawmemchr.c -exec cp linux/sets/rawmemchr.c {} \;
  # Debian leaves the manuals out of these, but not out of configure.
  case $name in
    make) no_doc make/doc; touch "$src/make/doc/make.1" ;;
    gawk) no_doc gawk/doc; no_doc gawk/awklib ;;
  esac
  echo "$sum" >"$src/$name/.ok"
}
no_doc() {
  mkdir -p "$src/$1"
  printf 'all install:\n' >"$src/$1/Makefile.in"
}

# Run a command with its output in a log, and show the end of it on failure.
quiet() {
  local log=$work/$1.log
  shift
  "$@" >>"$log" 2>&1 || { tail -30 "$log" >&2; echo "failed: $* (see $log)" >&2; return 1; }
}

# gnu NAME [OPTION]...: configure, make and install a package into sets-build/NAME/root.
gnu() {
  local name=$1 want
  shift
  unpack "$name"
  want=$(cat "$sys/.ok" "$src/$name/.ok" 2>/dev/null; echo "$@"; declare -f gnu)
  if [ "$(cat "$work/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  echo "   $name"
  rm -rf "${work:?}/$name"
  mkdir -p "$work/$name"
  : >"$work/$name.log"
  # Cross compiling, configure cannot run anything. It guesses well for musl. The
  # packages use <stdckdint.h> with bool, which clang refuses, or their own.
  quiet "$name" env -C "$work/$name" FORCE_UNSAFE_CONFIGURE=1 "$src/$name/configure" \
    --build=x86_64-pc-linux-gnu --host="$triple" --prefix=/usr --disable-nls \
    CC="$sys/cc" AR="$bin/llvm-ar" RANLIB="$bin/llvm-ranlib" STRIP="$bin/llvm-strip" \
    CFLAGS="-O2 -Wno-cheri-capability-misuse" ac_cv_header_stdckdint_h=no "$@"
  quiet "$name" make -C "$work/$name" -j"$jobs" MAKEINFO=true
  quiet "$name" make -C "$work/$name" DESTDIR="$work/$name/root" MAKEINFO=true install
  echo "$want" >"$work/$name/.ok"
}

base() {
  # Terminal descriptions are compiled into ncurses, so there is no terminfo to load.
  gnu ncurses --without-cxx --without-cxx-binding --without-ada --without-manpages \
    --without-tests --without-debug --without-progs --enable-widec --disable-db-install \
    --with-fallbacks=xterm-256color,xterm,vt100,vt220,linux,screen-256color,tmux-256color
  for l in ncurses curses; do ln -sf libncursesw.a "$work/ncurses/root/usr/lib/lib$l.a"; done
  local curses=(CPPFLAGS="-I$work/ncurses/root/usr/include -I$work/ncurses/root/usr/include/ncursesw"
    LDFLAGS="-L$work/ncurses/root/usr/lib")
  gnu bash --without-bash-malloc --with-curses "${curses[@]}" \
    bash_cv_termcap_lib=libncursesw bash_cv_func_sigsetjmp=present bash_cv_getcwd_malloc=yes \
    bash_cv_job_control_missing=present bash_cv_sys_named_pipes=present bash_cv_wcontinued_broken=no \
    ac_cv_func_strtoimax=yes bash_cv_func_strtoimax=no bash_cv_printf_a_format=yes bash_cv_unusable_rtsigs=no
  gnu coreutils --enable-single-binary=symlinks --without-libgmp --without-openssl
  gnu make --without-guile
  gnu findutils
  gnu diffutils
  gnu patch
  gnu sed
  gnu grep --disable-perl-regexp
  gnu gawk --disable-extensions --disable-pma --without-mpfr --without-readline
  gnu less "${curses[@]}"

  rm -rf "$sets/base"
  mkdir -p "$sets/base"
  for p in bash coreutils make findutils diffutils patch sed grep gawk less; do
    (cd "$work/$p/root/usr" && tar -cf - --exclude='share/*' --exclude=include --exclude=lib .) |
      tar -C "$sets/base" -xf -
  done
  rm -rf "$sets/base"/{share,libexec/awk,etc} "$sets/base"/bin/{bashbug,gawk-*,gawkbug,updatedb}
  find "$sets/base/bin" -type f -size +64k -exec "$bin/llvm-strip" {} +
}

# The patched source of the compiler, with what the guest's copy needs on top.
guest_source() {
  if [ -n "${LLVM_GUEST:-}" ]; then return; fi
  local want
  want=$(cat "$src/llvm/.ok" linux/sets/llvm.patch | sha256sum)
  if [ "$(cat "$guest/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  rm -rf "$guest"
  mkdir -p "$guest"
  git -C "$src/llvm" archive HEAD clang cmake compiler-rt libc libcxx libcxxabi libunwind lld \
    llvm runtimes third-party | tar -C "$guest" -x
  patch -d "$guest" -p1 -s <linux/cheri/llvm.patch
  patch -d "$guest" -p1 -s <linux/sets/llvm.patch
  echo "$want" >"$guest/.ok"
}

# libc++, libc++abi, libunwind and libatomic, which has the 64-bit atomics, all static;
# and `c++` for them, like the sysroot's `cc`.
cxx() {
  guest_source
  local want
  want=$(cat "$sys/.ok" 2>/dev/null; declare -f cxx)
  if [ "$(cat "$cxx/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  : >"$work/cxx.log"
  rm -rf "$cxx" "$work/cxx"
  quiet cxx cmake -G Ninja -S "$guest/runtimes" -B "$work/cxx" \
    -DLLVM_ENABLE_RUNTIMES="libunwind;libcxxabi;libcxx" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=riscv32 -DCMAKE_INSTALL_PREFIX="$cxx" \
    -DCMAKE_C_COMPILER="$sys/cc" -DCMAKE_CXX_COMPILER="$sys/cc" -DCMAKE_ASM_COMPILER="$sys/cc" \
    -DCMAKE_AR="$bin/llvm-ar" -DCMAKE_RANLIB="$bin/llvm-ranlib" -DCMAKE_NM="$bin/llvm-nm" \
    -DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY -DCMAKE_CXX_COMPILER_WORKS=ON \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_DOCS=OFF \
    -DLIBUNWIND_ENABLE_SHARED=OFF -DLIBUNWIND_INCLUDE_TESTS=OFF -DLIBUNWIND_USE_COMPILER_RT=ON \
    -DLIBCXXABI_ENABLE_SHARED=OFF -DLIBCXXABI_INCLUDE_TESTS=OFF -DLIBCXXABI_USE_LLVM_UNWINDER=ON \
    -DLIBCXXABI_USE_COMPILER_RT=ON \
    -DLIBCXX_ENABLE_SHARED=OFF -DLIBCXX_INCLUDE_TESTS=OFF -DLIBCXX_INCLUDE_BENCHMARKS=OFF \
    -DLIBCXX_HAS_MUSL_LIBC=ON -DLIBCXX_USE_COMPILER_RT=ON -DLIBCXX_CXX_ABI=libcxxabi
  quiet cxx ninja -C "$work/cxx" -j"$jobs" install
  # Atomics are not in the sysroot's libclang_rt, which came first.
  quiet cxx "$sys/cc" -O2 -c "$guest/compiler-rt/lib/builtins/atomic.c" -o "$work/atomic.o"
  "$bin/llvm-ar" rcs "$cxx/lib/libatomic.a" "$work/atomic.o"
  sed -e 's|^flags="|&--driver-mode=g++ -nostdinc++ -isystem '"$cxx/include/c++/v1 -isystem $cxx/include"' |' \
    -e "s|--start-group -lc |--start-group -L$cxx/lib -lc++ -lc++abi -lunwind -lc |" \
    -e 's|^# clang|# clang++|' "$sys/cc" >"$cxx/c++"
  chmod +x "$cxx/c++"
  echo "$want" >"$cxx/.ok"
}

# clang, lld and binutils as one program that runs in the guest.
compiler() {
  : >"$work/compiler.log"
  local tblgen=${NATIVE_TBLGEN:-$bin}
  # The cross compiler fails an assertion on what the flag turns off. The guest's own
  # is patched.
  local off=() o flags="-mllvm -insert-assert-align=false"
  for o in LLVM_ENABLE_{ASSERTIONS,BACKTRACES,CRASH_OVERRIDES,LIBEDIT,LIBXML2,LIBPFM,PIC,PLUGINS,THREADS,UNWIND_TABLES,ZLIB,ZSTD} \
    LLVM_INCLUDE_{TESTS,BENCHMARKS,EXAMPLES,DOCS,UTILS} CLANG_ENABLE_{STATIC_ANALYZER,OBJC_REWRITER,LIBXML2} \
    CLANG_INCLUDE_TESTS CLANG_PLUGIN_SUPPORT CLANG_BUILD_EXAMPLES CLANG_TOOL_CLANG_{SCAN_DEPS,INSTALLAPI}_BUILD \
    LLVM_TOOL_{SANCOV,DSYMUTIL}_BUILD \
    LLVM_TOOL_LLVM_{RC,MT,ML,LIPO,LIBTOOL_DARWIN,IFS,GSYMUTIL,DWP,DEBUGINFOD,DEBUGINFOD_FIND,PROFDATA,CGDATA}_BUILD; do
    off+=("-D$o=OFF")
  done
  quiet compiler cmake -G Ninja -S "$guest/llvm" -B "$work/compiler" "${off[@]}" \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_CXX_FLAGS_RELEASE="-O2 -DNDEBUG" \
    -DLLVM_ENABLE_PROJECTS="clang;lld" -DLLVM_TARGETS_TO_BUILD=RISCV \
    -DLLVM_DEFAULT_TARGET_TRIPLE="$triple" -DLLVM_HOST_TRIPLE="$triple" -DLLVM_TOOL_LLVM_DRIVER_BUILD=ON \
    -DCLANG_LINKS_TO_CREATE="clang++;clang-cpp;cc;c++" -DLLD_SYMLINKS_TO_CREATE=ld.lld \
    -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=riscv32 -DUNIX=1 \
    -DCMAKE_C_COMPILER="$sys/cc" -DCMAKE_CXX_COMPILER="$cxx/c++" -DCMAKE_ASM_COMPILER="$sys/cc" \
    -DCMAKE_AR="$bin/llvm-ar" -DCMAKE_RANLIB="$bin/llvm-ranlib" -DCMAKE_NM="$bin/llvm-nm" \
    -DCMAKE_C_FLAGS="$flags" -DCMAKE_CXX_FLAGS="$flags" -DCMAKE_EXE_LINKER_FLAGS="-L$cxx/lib" \
    -DLLVM_NATIVE_TOOL_DIR="$tblgen" -DLLVM_TABLEGEN="$tblgen/llvm-tblgen" -DCLANG_TABLEGEN="$tblgen/clang-tblgen" \
    -DCLANG_DEFAULT_LINKER=lld -DCLANG_DEFAULT_RTLIB=compiler-rt -DCLANG_DEFAULT_UNWINDLIB=libunwind \
    -DCLANG_DEFAULT_CXX_STDLIB=libc++ -DCMAKE_INSTALL_PREFIX=/usr
  quiet compiler ninja ${KEEP_GOING:+-k 0} -C "$work/compiler" -j"$jobs" llvm-driver
}

dev() {
  local d=$sets/dev rt h
  rm -rf "$d"
  mkdir -p "$d/bin" "$d/lib/clang/21/include" "$d/lib/clang/21/lib/linux"
  "$bin/llvm-strip" -o "$d/bin/llvm" "$work/compiler/bin/llvm"
  # The program goes by the name that it is called by.
  for l in cc c++ clang clang++ clang-cpp ld ld.lld lld ar ranlib nm objcopy objdump strip readelf \
    size addr2line c++filt llvm-{ar,ranlib,nm,objcopy,objdump,strip,readelf,readobj,size,symbolizer}; do
    ln -s llvm "$d/bin/$l"
  done
  cp linux/sets/clang.cfg "$d/bin/"
  cp -r "$sys/include" "$d/"
  cp -r "$cxx/include/." "$work/ncurses/root/usr/include/." "$d/include/"
  cp -P "$sys"/lib/{*.o,lib*.a} "$cxx"/lib/lib*.a "$work"/ncurses/root/usr/lib/lib*.a "$d/lib/"
  rm "$d/lib/libclang_rt.builtins.a"
  # clang's own headers, without those for other processors.
  for h in "$("$bin/clang" -print-resource-dir)"/include/*; do
    case ${h##*/} in
      __std*.h | std*.h | cheri*.h | __float* | float.h | inttypes.h | iso646.h | limits.h | module.modulemap | \
        riscv_*.h | sifive_*.h | tgmath.h | unwind.h | varargs.h) cp "$h" "$d/lib/clang/21/include/" ;;
    esac
  done
  rt=$d/lib/clang/21/lib/linux
  cp "$sys/lib/libclang_rt.builtins.a" "$rt/libclang_rt.builtins-riscv32.a"
  for o in begin end; do
    "$sys/cc" -O2 -c "$guest/compiler-rt/lib/builtins/crt$o.c" -o "$rt/clang_rt.crt$o-riscv32.o"
  done
}

disks() {
  mkdir -p "$OUT/disks"
  for set in ${SETS:-base dev}; do
    rm -f "$OUT/disks/$set.img"
    mkfs.erofs -T1 --all-root -U 00000000-0000-0000-0000-000000000000 --quiet \
      "$OUT/disks/$set.img" "$sets/$set/"
  done
  node scripts/split-disks.mjs "$OUT/disks"
}

for step in ${*:-base cxx compiler dev disks}; do
  echo "== $step"
  "$step"
done
