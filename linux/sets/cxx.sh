# shellcheck shell=bash
# A step of scripts/build-sets.sh.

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
    -DLIBCXXABI_USE_COMPILER_RT=ON -DLIBCXXABI_HAS_CXA_THREAD_ATEXIT_IMPL=OFF \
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
