# shellcheck shell=bash
# A step of scripts/build-sets.sh.

dev() {
  local d=$sets/dev rt h
  rm -rf "$d"
  mkdir -p "$d/bin" "$d/lib/clang/21/include" "$d/lib/clang/21/lib/linux"
  "$bin/llvm-strip" -o "$d/bin/llvm" "$work/compiler/bin/llvm"
  # The program goes by the name that it is called by.
  for l in cc c++ clang clang++ clang-cpp ld ld.lld lld ar ranlib nm objcopy objdump strip readelf \
    size addr2line c++filt llvm-{ar,ranlib,nm,objcopy,objdump,strip,readelf,readobj,size,symbolizer}; do
    ln -s llvm "$d/bin/$l"
  done
  cp linux/sets/clang{,++}.cfg "$d/bin/"
  ln -s clang.cfg "$d/bin/clang-cpp.cfg"
  # What Nix made is read-only.
  cp -r --no-preserve=mode "$sys/include" "$d/"
  cp -r --no-preserve=mode "$cxx/include/." "$work/ncurses/root/usr/include/." "$d/include/"
  cp -P --no-preserve=mode "$sys"/lib/{*.o,lib*.a} "$cxx"/lib/lib*.a "$work"/ncurses/root/usr/lib/lib*.a "$d/lib/"
  rm "$d/lib/libclang_rt.builtins.a"
  # clang asks for libc++ alone.
  "$bin/llvm-ar" qcL "$d/lib/libc++.a" "$d/lib/libc++abi.a"
  # clang's own headers, without those for other processors.
  for h in "$("$bin/clang" -print-resource-dir)"/include/*; do
    case ${h##*/} in
      __std*.h | std*.h | cheri*.h | __float* | float.h | inttypes.h | iso646.h | limits.h | module.modulemap | \
        riscv_*.h | sifive_*.h | tgmath.h | unwind.h | varargs.h) cp "$h" "$d/lib/clang/21/include/" ;;
    esac
  done
  rt=$d/lib/clang/21/lib/linux
  cp "$sys/lib/libclang_rt.builtins.a" "$rt/libclang_rt.builtins-riscv32.a"
  for o in begin end; do
    "$sys/cc" -O2 -c "$guest/compiler-rt/lib/builtins/crt$o.c" -o "$rt/clang_rt.crt$o-riscv32.o"
  done
}
