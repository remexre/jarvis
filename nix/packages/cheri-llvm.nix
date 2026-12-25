# clang and lld with RVY, and the binutils that the guest's builds use. Built as
# in scripts/build-cheri.sh; only what gets installed is less.
{ lib, stdenv, cmake, ninja, python3, src, patches }:

stdenv.mkDerivation {
  name = "cheri-llvm-21";
  inherit src patches;
  nativeBuildInputs = [ cmake ninja python3 ];
  cmakeDir = "../llvm";
  cmakeBuildType = "Release";
  cmakeFlags = lib.mapAttrsToList lib.cmakeFeature {
    LLVM_ENABLE_PROJECTS = "clang;lld";
    LLVM_TARGETS_TO_BUILD = "RISCV";
    LLVM_DEFAULT_TARGET_TRIPLE = "riscv32-unknown-linux-musl";
    LLVM_DISTRIBUTION_COMPONENTS = lib.concatStringsSep ";" [
      "clang"
      "clang-resource-headers"
      "lld"
      "llvm-ar"
      "llvm-nm"
      "llvm-objcopy"
      "llvm-objdump"
      "llvm-ranlib"
      "llvm-readelf"
      "llvm-readobj"
      "llvm-strip"
    ];
    # A git checkout would find these for itself. The kernel prints them.
    LLVM_FORCE_VC_REVISION = src.rev;
    LLVM_FORCE_VC_REPOSITORY = "https://github.com/CHERI-Alliance/llvm-project";
  } ++ lib.mapAttrsToList lib.cmakeBool {
    LLVM_ENABLE_ASSERTIONS = true;
    LLVM_INCLUDE_TESTS = false;
    LLVM_INCLUDE_BENCHMARKS = false;
    LLVM_INCLUDE_EXAMPLES = false;
    LLVM_INCLUDE_DOCS = false;
    BUILD_SHARED_LIBS = false;
  };
  ninjaFlags = [ "distribution" ];
  installTargets = [ "install-distribution" ];
  # Over an hour on four cores.
  requiredSystemFeatures = [ "big-parallel" ];
}
