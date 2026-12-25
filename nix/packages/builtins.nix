# compiler-rt's builtins, as lib/NAME.a, by scripts/build-builtins.sh. `cc` is
# the compiler with its target's flags.
{ stdenv, llvm, name, src, archive, cc }:

stdenv.mkDerivation {
  inherit name src;
  dontConfigure = true;
  buildPhase = ''
    mkdir -p $out/lib
    AR=${llvm}/bin/llvm-ar bash ${../../scripts/build-builtins.sh} . $out/lib/${archive} ${cc}
  '';
  dontInstall = true;
  dontFixup = true;
}
