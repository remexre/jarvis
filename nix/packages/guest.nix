# The bare-metal programs in guest/, by scripts/build-guest.sh.
{ lib, stdenvNoCC, llvm-tools, cheri-llvm }:

stdenvNoCC.mkDerivation {
  name = "guest-programs";
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [ ../../guest ../../scripts/build-guest.sh ];
  };
  nativeBuildInputs = [ llvm-tools ];
  CHERI_LLVM = "${cheri-llvm}/bin";
  buildPhase = "bash scripts/build-guest.sh";
  installPhase = "cp -r target/guest $out";
  dontFixup = true;
}
