# musl, the kernel's headers and compiler-rt, laid out for clang's driver, and
# `cc`, which compiles for them. As in scripts/build-linux.sh.
{ stdenv, runtimeShell, callPackage, llvm, musl, compiler-rt, headers }:

let
  clang = "${llvm}/bin/clang --target=riscv32-linux-musl -march=rv32imac -mabi=ilp32";
  # clang's driver wants this under libgcc's name.
  rt = callPackage ./builtins.nix {
    name = "linux-builtins";
    src = compiler-rt;
    archive = "libgcc.a";
    cc = clang;
    inherit llvm;
  };
in
stdenv.mkDerivation {
  name = "linux-sysroot";
  src = musl;
  configurePhase = ''
    mkdir -p $out/{include,lib}
    cp ${rt}/lib/libgcc.a $out/lib/
    chmod u+w $out/lib/libgcc.a
    # Older clangs call this for __builtin___clear_cache. With one hart, fence.i will do.
    echo 'void __clear_cache(void *a, void *b) { __asm__ volatile("fence.i"); }' |
      ${clang} -O2 -c -x c - -o clear_cache.o
    ${llvm}/bin/llvm-ar rs $out/lib/libgcc.a clear_cache.o
    ${llvm}/bin/llvm-ar rc $out/lib/libgcc_eh.a
    ${clang} -c -x c /dev/null -o $out/lib/crtbeginT.o
    cp $out/lib/crtbeginT.o $out/lib/crtend.o
    ./configure --target=riscv32 --prefix=$out --syslibdir=$out/lib --disable-shared \
      CC="${clang}" LIBCC=$out/lib/libgcc.a AR=${llvm}/bin/llvm-ar RANLIB=${llvm}/bin/llvm-ranlib
  '';
  enableParallelBuilding = true;
  postInstall = ''
    cp -r --no-preserve=mode ${headers}/include/. $out/include/
    ln -s . $out/usr
    cat >$out/cc <<END
    #!${runtimeShell}
    exec ${clang} --sysroot=$out -B$out/lib -L$out/lib --ld-path=${llvm}/bin/ld.lld \
      -static -Wno-unused-command-line-argument "\$@"
    END
    chmod +x $out/cc
  '';
  dontFixup = true;
}
