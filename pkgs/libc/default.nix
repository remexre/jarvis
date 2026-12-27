# musl and the kernel's headers, to compile with in the guest.
{ runCommand, sysroot }:

runCommand "libc" { __structuredAttrs = true; unsafeDiscardReferences.out = true; } ''
  mkdir -p $out/lib
  cp -r ${sysroot}/include $out/
  cp -P ${sysroot}/lib/{*.o,lib*.a} $out/lib/
  rm $out/lib/libclang_rt.builtins.a # clang has it where it looks for it
''
