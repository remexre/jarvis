# libc++, libc++abi, libunwind and libatomic, which has the 64-bit atomics, all static, and in
# `cxx` a `c++` for them, like the sysroot's `cc`.
{ stdenv, runCommand, cmake, ninja, python3, lib, toolchain, sysroot, llvm-source }:

let
  tools = {
    CMAKE_C_COMPILER = "${sysroot}/cc";
    CMAKE_CXX_COMPILER = "${sysroot}/cc";
    CMAKE_ASM_COMPILER = "${sysroot}/cc";
    CMAKE_AR = "${toolchain}/bin/llvm-ar";
    CMAKE_RANLIB = "${toolchain}/bin/llvm-ranlib";
    CMAKE_NM = "${toolchain}/bin/llvm-nm";
  };
  libcxx = stdenv.mkDerivation {
    name = "libcxx";
    src = llvm-source;
    nativeBuildInputs = [ cmake ninja python3 ];
    dontUseCmakeConfigure = true;
    cmakeFlags = lib.mapAttrsToList lib.cmakeFeature (tools // {
      LLVM_ENABLE_RUNTIMES = "libunwind;libcxxabi;libcxx";
      CMAKE_BUILD_TYPE = "Release";
      CMAKE_SYSTEM_NAME = "Linux";
      CMAKE_SYSTEM_PROCESSOR = "riscv32";
      CMAKE_TRY_COMPILE_TARGET_TYPE = "STATIC_LIBRARY";
      LIBCXX_CXX_ABI = "libcxxabi";
    }) ++ lib.mapAttrsToList lib.cmakeBool {
      CMAKE_CXX_COMPILER_WORKS = true;
      LLVM_INCLUDE_TESTS = false;
      LLVM_INCLUDE_DOCS = false;
      LIBUNWIND_ENABLE_SHARED = false;
      LIBUNWIND_INCLUDE_TESTS = false;
      LIBUNWIND_USE_COMPILER_RT = true;
      LIBCXXABI_ENABLE_SHARED = false;
      LIBCXXABI_INCLUDE_TESTS = false;
      LIBCXXABI_USE_LLVM_UNWINDER = true;
      LIBCXXABI_USE_COMPILER_RT = true;
      LIBCXXABI_HAS_CXA_THREAD_ATEXIT_IMPL = false;
      LIBCXX_ENABLE_SHARED = false;
      LIBCXX_INCLUDE_TESTS = false;
      LIBCXX_INCLUDE_BENCHMARKS = false;
      LIBCXX_HAS_MUSL_LIBC = true;
      LIBCXX_USE_COMPILER_RT = true;
    };
    configurePhase = "cmake -G Ninja -S runtimes -B build -DCMAKE_INSTALL_PREFIX=$out $cmakeFlags";
    # Atomics are not in the sysroot's libclang_rt, which came first.
    buildPhase = ''
      ninja -C build -j $NIX_BUILD_CORES
      ${sysroot}/cc -O2 -c compiler-rt/lib/builtins/atomic.c -o atomic.o
    '';
    installPhase = ''
      ninja -C build install
      ${toolchain}/bin/llvm-ar rcs $out/lib/libatomic.a atomic.o
      # clang asks for libc++ alone.
      ${toolchain}/bin/llvm-ar qcL $out/lib/libc++.a $out/lib/libc++abi.a
    '';
    dontFixup = true;
    __structuredAttrs = false;
    passthru.cxx = runCommand "c++" { } ''
      mkdir -p $out/bin
      sed -e 's|^flags="|&--driver-mode=g++ -nostdinc++ -isystem ${libcxx}/include/c++/v1 -isystem ${libcxx}/include |' \
        -e 's|--start-group -lc |--start-group -L${libcxx}/lib -lc++ -lc++abi -lunwind -lc |' \
        -e 's|^# clang|# clang++|' ${sysroot}/cc >$out/bin/c++
      chmod +x $out/bin/c++
    '';
  };
in
libcxx
