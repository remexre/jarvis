# OpenSBI, plain RV32IMAC. Its scripts/carray.sh lists the SBI extensions in
# whatever order awk walks an array: gawk here, so not as on Debian with mawk.
{ stdenv, python3, llvm, name, src, patches ? [ ] }:

stdenv.mkDerivation {
  inherit name src patches;
  # clang looks for lld on the PATH, unless they are in one directory.
  nativeBuildInputs = [ python3 llvm ];
  postPatch = "patchShebangs scripts";
  makeFlags = [
    "LLVM=${llvm}/bin/"
    "PLATFORM=generic"
    "PLATFORM_RISCV_XLEN=32"
    "PLATFORM_RISCV_ISA=rv32imac_zicsr_zifencei"
    "PLATFORM_RISCV_ABI=ilp32"
    "FW_PIC=n"
    "FW_JUMP=n"
    "FW_PAYLOAD=n"
  ];
  enableParallelBuilding = true;
  installPhase = "install -Dm644 build/platform/generic/firmware/fw_dynamic.bin -t $out";
  dontFixup = true;
}
