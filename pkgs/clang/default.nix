# clang, lld and LLVM's binutils for the guest, to be used with `libc` and `libcxx`. They are one
# program, which goes by the name that it is called by.
{ runCommand, toolchain, sysroot, llvm, llvm-source }:

runCommand "clang" { __structuredAttrs = true; unsafeDiscardReferences.out = true; } ''
  bin=${toolchain}/bin full=${llvm}/bin/llvm
  mkdir -p $out/{bin,share,lib/clang/21/include,lib/clang/21/lib/linux}
  $bin/llvm-strip -o $out/bin/llvm $full
  for l in cc c++ clang clang++ clang-cpp ld ld.lld lld ar ranlib nm objcopy objdump strip readelf \
    size addr2line c++filt llvm-{ar,ranlib,nm,objcopy,objdump,strip,readelf,readobj,size,symbolizer}; do
    ln -s llvm $out/bin/$l
  done
  cp ${./clang.cfg} $out/bin/clang.cfg
  cp ${./. + "/clang++.cfg"} $out/bin/clang++.cfg
  ln -s clang.cfg $out/bin/clang-cpp.cfg

  # What of it a page reads early if it has run before, in blocks of 64 KiB: linux/init. That is
  # all but the functions that a hello.c does not need, which are behind the others.
  read -r text data < <($bin/llvm-readelf -SW $out/bin/llvm | awk '
    { sub(/^ *\[ *[0-9]+\] /, "") } $1 == ".text" { t = $3 "," $4 } $1 == ".got" { print t, $4 }')
  hot=$($bin/llvm-nm $full | awk 'NR == FNR { at[$3] = $1; next }
    $1 == "#ahead" { exit } $1 in at { last = at[$1] } END { print last }' - ${llvm.order})
  hot=$((0x$hot - 0x''${text%,*} + 0x''${text#*,}))
  printf 'bin/llvm %d %d\n' 0 $((hot / 65536 + 1)) $((0x$data / 65536)) \
    $((($(stat -c %s $out/bin/llvm) - 1) / 65536 - 0x$data / 65536 + 1)) >$out/share/ahead

  # clang's own headers, without those for other processors.
  for h in $($bin/clang -print-resource-dir)/include/*; do
    case ''${h##*/} in
      __std*.h | std*.h | cheri*.h | __float* | float.h | inttypes.h | iso646.h | limits.h | module.modulemap | \
        riscv_*.h | sifive_*.h | tgmath.h | unwind.h | varargs.h) cp $h $out/lib/clang/21/include/ ;;
    esac
  done
  rt=$out/lib/clang/21/lib/linux
  cp ${sysroot}/lib/libclang_rt.builtins.a $rt/libclang_rt.builtins-riscv32.a
  for o in begin end; do
    ${sysroot}/cc -O2 -c ${llvm-source}/compiler-rt/lib/builtins/crt$o.c -o $rt/clang_rt.crt$o-riscv32.o
  done
''
