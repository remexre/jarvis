# A Sail model as a shared library for jarvis-cosim, by scripts/build-sail.sh.
{ lib, stdenv, cmake, ninja, dtc, gmp, zlib, sail, src, model, patches }:

stdenv.mkDerivation {
  name = "sail-${model}";
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../scripts/build-sail.sh
      ../../crates/cosim/sail/oracle.cpp
      ../../crates/cosim/sail/oracle.h
      ../../crates/cosim/sail/platform.cpp
    ];
  };
  nativeBuildInputs = [ cmake ninja dtc ];
  buildInputs = [ gmp zlib ];
  dontUseCmakeConfigure = true;
  SAIL = sail;
  tree = src;
  sailPatches = patches;
  buildPhase = ''
    runHook preBuild
    # The script takes a tree that is there already.
    mkdir -p target/sail
    cp -r $tree target/sail/${model}-src
    chmod -R u+w target/sail/${model}-src
    for p in $sailPatches; do patch -d target/sail/${model}-src -p1 -i $p; done
    bash scripts/build-sail.sh ${model}
    runHook postBuild
  '';
  installPhase = "install -D target/sail/${model}.so -t $out";
}
