# Purecap musl, the CHERI kernel's headers and compiler-rt, and `cc`, which
# compiles purecap programs for them. As in scripts/build-cheri.sh.
{ stdenv, runtimeShell, callPackage, llvm, musl, muslPatches, compiler-rt, headers }:

let
  flags = "--target=riscv32-unknown-linux-musl -march=rv32ymac_zyhybrid -mabi=il32pc64 -mno-relax";
  rt = callPackage ./builtins.nix {
    name = "cheri-builtins";
    src = compiler-rt;
    archive = "libclang_rt.builtins.a";
    cc = "${llvm}/bin/clang ${flags}";
    inherit llvm;
  };
in
stdenv.mkDerivation {
  name = "cheri-sysroot";
  src = musl;
  patches = muslPatches;
  configurePhase = ''
    mkdir -p $out/{include,lib}
    cp ${rt}/lib/libclang_rt.builtins.a $out/lib/
    resource=$(${llvm}/bin/clang -print-resource-dir)/include
    ./configure --target=riscv32 --prefix=$out --disable-shared --enable-caprelocs \
      CC=${llvm}/bin/clang CFLAGS="${flags} -O2 -isystem $resource" \
      LIBCC=$out/lib/libclang_rt.builtins.a \
      AR=${llvm}/bin/llvm-ar RANLIB=${llvm}/bin/llvm-ranlib
  '';
  enableParallelBuilding = true;
  postInstall = ''
    cp -r --no-preserve=mode ${headers}/include/. $out/include/
    cat >$out/cc <<END
    #!${runtimeShell}
    # clang for purecap programs on musl. It links static ones. This clang leaves
    # alloca(n) without a tag if no bounds can express n, so round n up.
    flags="${flags} -fuse-ld=lld -Wno-unused-command-line-argument
      -D__builtin_alloca(n)=__builtin_alloca(__builtin_cheri_round_representable_length(n))
      -nostdinc -isystem $out/include -isystem $resource"
    for a; do
      case \$a in -c|-S|-E|-M|-MM|-r|-nostdlib|-Wl,-r) exec ${llvm}/bin/clang \$flags "\$@";; esac
    done
    exec ${llvm}/bin/clang \$flags -static -nostdlib $out/lib/crt1.o $out/lib/crti.o "\$@" \
      -L$out/lib -Wl,--start-group -lc $out/lib/libclang_rt.builtins.a -Wl,--end-group $out/lib/crtn.o
    END
    chmod +x $out/cc
  '';
  dontFixup = true;
}
