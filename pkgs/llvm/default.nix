# clang, lld and binutils as one program, with its symbols. The package `clang` is what goes into
# the guest. **An hour on 4 cores**, so what does not matter to the compiler's code belongs there.
#
# It is compiled with a profile of what it does in the guest, llvm.prof.xz, and its functions
# are in the order of llvm.order.xz: docs/speed.md. `probes` is the one that the first is made with.
{
  stdenv, runCommand, lib, cmake, ninja, python3, xz, llvmPackages,
  toolchain, sysroot, llvm-source, libcxx, target,
}:

let
  # In a form that takes no time to read.
  profile = runCommand "llvm.prof" { nativeBuildInputs = [ xz llvmPackages.llvm ]; } ''
    xz -dc ${./llvm.prof.xz} >text
    llvm-profdata merge --sample --extbinary --use-md5 -o $out text
  '';
  order = runCommand "llvm.order" { nativeBuildInputs = [ xz ]; } "xz -dc ${./llvm.order.xz} >$out";

  # The tools that LLVM's build runs, which the cross compiler's package does not have.
  tblgen = stdenv.mkDerivation {
    name = "llvm-tblgen";
    src = llvm-source;
    nativeBuildInputs = [ cmake ninja python3 ];
    cmakeDir = "../llvm";
    cmakeBuildType = "Release";
    cmakeFlags = [
      "-DLLVM_ENABLE_PROJECTS=clang" "-DLLVM_TARGETS_TO_BUILD=RISCV"
      "-DLLVM_INCLUDE_TESTS=OFF" "-DLLVM_INCLUDE_BENCHMARKS=OFF"
    ];
    ninjaFlags = [ "llvm-tblgen" "llvm-min-tblgen" "clang-tblgen" ];
    installPhase = "install -D bin/*-tblgen -t $out/bin";
  };

  build = { name, flags, link ? [ ] }: stdenv.mkDerivation {
    inherit name;
    src = llvm-source;
    nativeBuildInputs = [ cmake ninja python3 ];
    requiredSystemFeatures = [ "big-parallel" ];
    __structuredAttrs = true; # for spaces in cmakeFlags
    unsafeDiscardReferences.out = true;
    dontUseCmakeConfigure = true;
    cmakeFlags = lib.mapAttrsToList lib.cmakeFeature (
      let f = lib.concatStringsSep " " ([
        # The cross compiler fails an assertion on what this turns off. The guest's own is patched.
        "-mllvm -insert-assert-align=false"
        "-fpseudo-probe-for-profiling"
      ] ++ flags); in {
      CMAKE_BUILD_TYPE = "Release";
      CMAKE_CXX_FLAGS_RELEASE = "-O2 -DNDEBUG";
      LLVM_ENABLE_PROJECTS = "clang;lld";
      LLVM_TARGETS_TO_BUILD = "RISCV";
      LLVM_DEFAULT_TARGET_TRIPLE = target;
      LLVM_HOST_TRIPLE = target;
      CLANG_LINKS_TO_CREATE = "clang++;clang-cpp;cc;c++";
      LLD_SYMLINKS_TO_CREATE = "ld.lld";
      CMAKE_SYSTEM_NAME = "Linux";
      CMAKE_SYSTEM_PROCESSOR = "riscv32";
      CMAKE_C_COMPILER = "${sysroot}/cc";
      CMAKE_CXX_COMPILER = "${libcxx.cxx}/bin/c++";
      CMAKE_ASM_COMPILER = "${sysroot}/cc";
      CMAKE_AR = "${toolchain}/bin/llvm-ar";
      CMAKE_RANLIB = "${toolchain}/bin/llvm-ranlib";
      CMAKE_NM = "${toolchain}/bin/llvm-nm";
      CMAKE_C_FLAGS = f;
      CMAKE_CXX_FLAGS = f;
      # A program is one reservation of address space, rounded out to what bounds can express.
      # For a large one that would start at 0, below what may be mapped.
      CMAKE_EXE_LINKER_FLAGS = lib.concatStringsSep " " ([ "-L${libcxx}/lib" "-Wl,--image-base=0x400000" ] ++ link);
      LLVM_NATIVE_TOOL_DIR = "${tblgen}/bin";
      LLVM_TABLEGEN = "${tblgen}/bin/llvm-tblgen";
      CLANG_TABLEGEN = "${tblgen}/bin/clang-tblgen";
      CLANG_DEFAULT_LINKER = "lld";
      CLANG_DEFAULT_RTLIB = "compiler-rt";
      CLANG_DEFAULT_UNWINDLIB = "libunwind";
      CLANG_DEFAULT_CXX_STDLIB = "libc++";
      CMAKE_INSTALL_PREFIX = "/usr";
    }) ++ [ "-DUNIX=1" "-DLLVM_TOOL_LLVM_DRIVER_BUILD=ON" ] ++ map (o: "-D${o}=OFF") ([ "LLVM_APPEND_VC_REV" ]
      ++ map (o: "LLVM_ENABLE_${o}") [
        "ASSERTIONS" "BACKTRACES" "CRASH_OVERRIDES" "LIBEDIT" "LIBXML2" "LIBPFM" "PIC" "PLUGINS" "THREADS"
        "UNWIND_TABLES" "ZLIB" "ZSTD"
      ]
      ++ map (o: "LLVM_INCLUDE_${o}") [ "TESTS" "BENCHMARKS" "EXAMPLES" "DOCS" "UTILS" ]
      ++ map (o: "CLANG_${o}") [
        "ENABLE_STATIC_ANALYZER" "ENABLE_OBJC_REWRITER" "ENABLE_LIBXML2" "INCLUDE_TESTS" "PLUGIN_SUPPORT"
        "BUILD_EXAMPLES" "TOOL_CLANG_SCAN_DEPS_BUILD" "TOOL_CLANG_INSTALLAPI_BUILD"
      ]
      ++ map (o: "LLVM_TOOL_${o}_BUILD") [
        "SANCOV" "DSYMUTIL" "LLVM_RC" "LLVM_MT" "LLVM_ML" "LLVM_LIPO" "LLVM_LIBTOOL_DARWIN" "LLVM_IFS"
        "LLVM_GSYMUTIL" "LLVM_DWP" "LLVM_DEBUGINFOD" "LLVM_DEBUGINFOD_FIND" "LLVM_PROFDATA" "LLVM_CGDATA"
      ]);
    configurePhase = ''cmake -G Ninja -S llvm -B build "''${cmakeFlags[@]}"'';
    buildPhase = "ninja -C build -j $NIX_BUILD_CORES llvm-driver";
    installPhase = "install -D build/bin/llvm -t $out/bin";
    dontFixup = true;
  };
in
(build {
  name = "llvm";
  flags = [
    "-fno-unique-internal-linkage-names" # they would depend on where the source is
    "-fprofile-sample-use=${profile}"
  ];
  # What starts together goes next to each other.
  link = [ "-Wl,--symbol-ordering-file=${order},--no-warn-symbol-ordering" ];
}).overrideAttrs { passthru = { inherit order; probes = build { name = "llvm-probes"; flags = [ ]; }; }; }
