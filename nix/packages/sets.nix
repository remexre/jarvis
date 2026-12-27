# The sets of programs on read-only disks. Each piece is a step of
# scripts/build-sets.sh, which has the versions, the flags and the reasons.
{
  lib, stdenv, runCommand, fetchurl, applyPatches, bison, flex, cmake, ninja, python3, perl, tcl, zlib, zstd,
  erofs-utils, ncurses, nodejs-slim, llvmPackages,
  llvm, sysroot, llvm-source, gdb-source,
}:

let
  # What a list such as linux/sets/sources.list has, and where build-sets.sh looks for it.
  tarballs = list: map (line: let s = lib.splitString " " line; in fetchurl {
    sha256 = lib.elemAt s 1;
    url = lib.optionalString (! lib.hasPrefix "https:" (lib.elemAt s 2)) "http://archive.ubuntu.com/ubuntu/pool/" + lib.elemAt s 2;
    # A + in a store path is fine, but build-sets.sh looks for the name as it is.
    name = baseNameOf (lib.elemAt s 2);
  }) (lib.splitString "\n" (lib.trim (builtins.readFile list)));
  link-tarballs = list: ''
    for f in ${toString (tarballs list)}; do ln -s $f "$OUT/dl/''${f#*-}"; done
  '';
  # For steps that build packages with configure and make.
  gnu = [ ../../linux/sets/gnu.sh ../../linux/sets/rawmemchr.c ];

  # Runs a step with `files` of linux/sets, and what it needs of earlier steps in $OUT.
  step = name: files: attrs: setup: install: stdenv.mkDerivation ({
    name = "cheri-set-${name}";
    nativeBuildInputs = [ cmake ninja python3 ];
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
          ../../linux/sets/step.sh
          (../../linux/sets + "/${name}.sh")
        ] ++ files);
      }} tree
      chmod -R u+w tree
      export OUT=$PWD/out
      mkdir -p $OUT/dl $OUT/sets-build
      ln -s ${sysroot} $OUT/sysroot
      ${setup}
      bash tree/linux/sets/step.sh ${name}
    '';
    installPhase = install;
  } // attrs);

  # For steps that link with the ncurses of `base`.
  with-ncurses = base: ''
    mkdir $OUT/sets-build/ncurses
    ln -s ${base}/ncurses $OUT/sets-build/ncurses/root
  '';
  # A few programs that go on the disk `tools` after its own.
  small = name: files: inputs: setup: install: step name
    ([ (../../linux/sets + "/${name}-sources.list") ] ++ files ++ gnu) { nativeBuildInputs = inputs; }
    (link-tarballs (../../linux/sets + "/${name}-sources.list") + setup) ''
      mkdir $out
      cp -r $OUT/sets/${name} $out/set
      cp -r $OUT/man/${name} $out/man
      ${install}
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
  guest-base = step "base" ([ ../../linux/sets/sources.list ../../linux/sets/bash.patch ] ++ gnu) {
    # Its tic and infocmp make the terminal descriptions that go into the guest's.
    nativeBuildInputs = [ ncurses ];
  }
    (link-tarballs ../../linux/sets/sources.list) ''
    mkdir $out
    cp -r $OUT/sets/base $out/set
    cp -r $OUT/man/base $out/man
    cp -r $OUT/sets-build/ncurses/root $out/ncurses
  '';
  # doas and shadow, which go on the same disk.
  guest-accounts = step "accounts" ([ ../../linux/sets/accounts-sources.list ../../linux/sets/shadow.patch ] ++ gnu) {
    nativeBuildInputs = [ bison ];
  } (link-tarballs ../../linux/sets/accounts-sources.list) ''
    mkdir $out
    cp -r $OUT/sets/accounts $out/set
    cp -r $OUT/man/accounts $out/man
  '';
  # vim, tmux and git.
  guest-tools = step "tools" ([
    ../../linux/sets/tools-sources.list
    ../../linux/sets/vim.patch
    ../../linux/sets/tmux.patch
  ] ++ gnu) { } ''
    ${link-tarballs ../../linux/sets/tools-sources.list}
    ${with-ncurses guest-base}
  '' ''
    mkdir $out
    cp -r $OUT/sets/tools $out/set
    cp -r $OUT/man/tools $out/man
  '';
  # mandoc, and the pages of git and make.
  guest-man = small "man" [ ] [ zlib zstd ] "" ''
    cp -r $OUT/man/git $out/git
    cp $OUT/man/makewhatis $out/
  '';
  guest-util-linux = small "util-linux" [ ] [ bison flex ] (with-ncurses guest-base) "";
  guest-iproute2 = small "iproute2" [ ../../linux/sets/iproute2.patch ] [ bison flex ] "" "";
  # Without perl it leaves out its manual, and says so in passing.
  guest-curl = small "curl" [ ] [ perl zstd ] "" "";
  guest-sqlite = small "sqlite" [ ] [ tcl ] (with-ncurses guest-base) "cp -r $OUT/sets/sqlite-dev $out/dev";
  guest-file = small "file" [ ] [ ] "" "";
  # The C++ libraries, and `c++` beside the sysroot's `cc`.
  cheri-cxx = step "cxx" [ ] { LLVM_GUEST = guest-llvm-source; } "export CXX_PREFIX=$out" "true";
  # gdb that runs in the guest, and a program to try it on.
  guest-gdb = step "gdb" ([
    ../../linux/sets/gdb-sources.list
    ../../linux/sets/gdb.patch
    ../../linux/gdb/check.sh
    ../../linux/gdb/list.c
    ../../linux/gdb/ptracetest.c
    ../../linux/cheri/starttest.c
  ] ++ gnu) {
    GDB_SOURCE = applyPatches {
      name = "guest-gdb-source";
      src = gdb-source;
      patches = [ ../../linux/sets/gdb.patch ];
    };
    nativeBuildInputs = [ bison flex ];
  } ''
    ${link-tarballs ../../linux/sets/gdb-sources.list}
    ln -s ${cheri-cxx} $OUT/cxx
    mkdir $OUT/sets-build/ncurses
    ln -s ${guest-base}/ncurses $OUT/sets-build/ncurses/root
  '' ''
    mkdir $out
    cp -r $OUT/sets/gdb $out/set
  '';
  # clang and lld that run in the guest. As much work as cheri-llvm.
  compile = files: attrs: step "compiler" files ({
    LLVM_GUEST = guest-llvm-source;
    requiredSystemFeatures = [ "big-parallel" ];
  } // attrs) ''
    ln -s ${cheri-cxx} $OUT/cxx
    export NATIVE_TBLGEN=${tblgen}/bin
  '' "install -D $OUT/sets-build/compiler*/bin/llvm -t $out/bin";
  guest-llvm = compile [ ../../linux/sets/llvm.prof.xz ../../linux/sets/llvm.order.xz ] {
    nativeBuildInputs = [ cmake ninja python3 llvmPackages.llvm ];
    # The one that `guest-llvm-prof` is made with.
    passthru.for-pgo = compile [ ] { FOR_PGO = 1; };
  };
  # The same with headers and libraries.
  guest-dev = step "dev" [ ../../linux/sets/llvm.order.xz ../../linux/sets/clang.cfg (../../linux/sets + "/clang++.cfg") ] { LLVM_GUEST = guest-llvm-source; } ''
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
  } ''
    mkdir $OUT/sets $OUT/man
    ${lib.concatStrings (lib.mapAttrsToList (name: piece: ''
      ln -s ${piece}/set $OUT/sets/${name}
      [ ! -d ${piece}/man ] || ln -s ${piece}/man $OUT/man/${name}
    '') {
      base = guest-base;
      accounts = guest-accounts;
      tools = guest-tools;
      man = guest-man;
      util-linux = guest-util-linux;
      iproute2 = guest-iproute2;
      curl = guest-curl;
      sqlite = guest-sqlite;
      file = guest-file;
      dev = guest-dev;
      gdb = guest-gdb;
    })}
    ln -s ${guest-man}/{git,makewhatis} $OUT/man/
    ln -s ${guest-sqlite}/dev $OUT/sets/sqlite-dev
  '' "cp -r $OUT/disks $out";
}
