# How often each part of the guest's clang runs, or in which order to put them: see
# scripts/build-pgo.sh, which `what` is for.
{ lib, runCommand, rust, erofs-utils, llvm, cheri-images, cheri-llvm, musl, what, clang }:

let
  profiler = rust {
    name = "jarvis-profiler";
    crates = [ "9p" "core" "run" ];
    files = [ ../../crates/run/examples/profile ];
    cargoFlags = "-p jarvis-run --example profile";
    installPhase = "install -D target/release/examples/profile $out/bin/jarvis-profiler";
  };
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [ ../../linux/sets/pgo ../../scripts/build-pgo.sh ];
  };
in
runCommand "guest-llvm-${what}" { nativeBuildInputs = [ erofs-utils llvm ]; } ''
  mkdir $out
  export DIR=${cheri-images} MUSL=${musl} CLANG=${clang}/bin/llvm CHERI_LLVM=${cheri-llvm}/bin
  PROFILER=${profiler}/bin/jarvis-profiler bash ${src}/scripts/build-pgo.sh ${what} $out
''
