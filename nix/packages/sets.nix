# The sets of programs on read-only disks. Each piece is a step of
# scripts/build-sets.sh, which has the versions, the flags and the reasons.
{
  lib, stdenv, runCommand, fetchurl, applyPatches, bison, flex, cmake, ncurses, ninja, python3,
  erofs-utils, nodejs-slim,
  llvm, sysroot, llvm-source, gdb-source,
}:

let
  tarballs = map (line: let s = lib.splitString " " line; in fetchurl {
    sha256 = lib.elemAt s 1;
    url = "http://archive.ubuntu.com/ubuntu/pool/${lib.elemAt s 2}";
    # A + in a store path is fine, but build-sets.sh looks for the name as it is.
    name = baseNameOf (lib.elemAt s 2);
  }) (lib.splitString "\n" (lib.trim (builtins.readFile ../../linux/sets/sources.list)));

  # Runs a step with `files` of linux/sets, and what it needs of earlier steps in $OUT.
  step = name: files: attrs: setup: install: stdenv.mkDerivation ({
    name = "cheri-set-${name}";
    nativeBuildInputs = [ cmake ninja python3 ]
      ++ lib.optional (name == "base") ncurses;   # tic and infocmp
    dontUnpack = true;
    dontConfigure = true;
    dontFixup = true;
    CHERI_LLVM = "${llvm}/bin";
    # The hooks of these flags are for programs that run here.
    hardeningDisable = [ "all" ];
    buildPhase = ''
      cp -r ${lib.fileset.toSource {
        root = ../..;
        fileset = lib.fileset.unions ([
          ../../scripts/build-sets.sh
          (../../linux/sets + "/${name}.sh")
        ] ++ files);
      }} tree
      chmod -R u+w tree
      export OUT=$PWD/out
      mkdir -p $OUT/dl $OUT/sets-build
      ln -s ${sysroot} $OUT/sysroot
      ${setup}
      bash tree/scripts/build-sets.sh ${name}
    '';
    installPhase = install;
  } // attrs);

  link-tarballs = ''
    for f in ${toString tarballs}; do ln -s $f "$OUT/dl/''${f#*-}"; done
  '';

  # What the guest runs differs from the cross compiler by linux/sets/llvm.patch.
  guest-llvm-source = runCommand "guest-llvm-source" { } ''
    cp -r ${llvm-source} $out
    chmod -R u+w $out
    patch -d $out -p1 <${../../linux/cheri/llvm.patch}
    patch -d $out -p1 <${../../linux/sets/llvm.patch}
  '';
  # The two tools that LLVM's build runs, which cheri-llvm does not install.
  tblgen = stdenv.mkDerivation {
    name = "guest-llvm-tblgen";
    src = guest-llvm-source;
    nativeBuildInputs = [ cmake ninja python3 ];
    cmakeDir = "../llvm";
    cmakeBuildType = "Release";
    cmakeFlags = [
      "-DLLVM_ENABLE_PROJECTS=clang"
      "-DLLVM_TARGETS_TO_BUILD=RISCV"
      "-DLLVM_INCLUDE_TESTS=OFF"
      "-DLLVM_INCLUDE_BENCHMARKS=OFF"
    ];
    ninjaFlags = [ "llvm-tblgen" "llvm-min-tblgen" "clang-tblgen" ];
    installPhase = "install -D bin/*-tblgen -t $out/bin";
  };
in
rec {
  # bash, coreutils, make and so on, and ncurses for programs of one's own.
  guest-base = step "base" [ ../../linux/sets/sources.list ../../linux/sets/rawmemchr.c ] { } link-tarballs ''
    mkdir $out
    cp -r $OUT/sets/base $out/set
    cp -r $OUT/sets-build/ncurses/root $out/ncurses
  '';
  # The C++ libraries, and `c++` beside the sysroot's `cc`.
  cheri-cxx = step "cxx" [ ] { LLVM_GUEST = guest-llvm-source; } "export CXX_PREFIX=$out" "true";
  # gdb that runs in the guest, and a program to try it on.
  guest-gdb = step "gdb" [
    ../../linux/sets/base.sh
    ../../linux/sets/gdb.patch
    ../../linux/sets/rawmemchr.c
    ../../linux/sets/sources.list
    ../../linux/gdb/check.sh
    ../../linux/gdb/list.c
    ../../linux/gdb/ptracetest.c
  ] {
    GDB_SOURCE = applyPatches {
      name = "guest-gdb-source";
      src = gdb-source;
      patches = [ ../../linux/sets/gdb.patch ];
    };
    nativeBuildInputs = [ bison flex ];
  } ''
    ${link-tarballs}
    ln -s ${cheri-cxx} $OUT/cxx
    mkdir $OUT/sets-build/ncurses
    ln -s ${guest-base}/ncurses $OUT/sets-build/ncurses/root
  '' ''
    mkdir $out
    cp -r $OUT/sets/gdb $out/set
  '';
  # clang and lld that run in the guest. As much work as cheri-llvm.
  guest-llvm = step "compiler" [ ] {
    LLVM_GUEST = guest-llvm-source;
    requiredSystemFeatures = [ "big-parallel" ];
  } ''
    ln -s ${cheri-cxx} $OUT/cxx
    export NATIVE_TBLGEN=${tblgen}/bin
  '' "install -D $OUT/sets-build/compiler/bin/llvm -t $out/bin";
  # The same with headers and libraries.
  guest-dev = step "dev" [ ../../linux/sets/clang.cfg ] { LLVM_GUEST = guest-llvm-source; } ''
    ln -s ${cheri-cxx} $OUT/cxx
    mkdir -p $OUT/sets-build/{compiler/bin,ncurses}
    ln -s ${guest-llvm}/bin/llvm $OUT/sets-build/compiler/bin/
    ln -s ${guest-base}/ncurses $OUT/sets-build/ncurses/root
  '' ''
    mkdir $out
    cp -r $OUT/sets/dev $out/set
  '';
  # Images of them, whole and in the pieces that a page fetches.
  cheri-disks = step "disks" [ ../../scripts/split-disks.mjs ] {
    nativeBuildInputs = [ erofs-utils nodejs-slim ];
    SETS = "base gdb";
  } ''
    mkdir $OUT/sets
    ln -s ${guest-base}/set $OUT/sets/base
    ln -s ${guest-gdb}/set $OUT/sets/gdb
  '' "cp -r $OUT/disks $out";
}
