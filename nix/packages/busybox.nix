# BusyBox with linux/busybox.config, made with a sysroot's `cc`.
{ stdenv, llvm, name, src, sysroot }:

stdenv.mkDerivation {
  inherit name src;
  postPatch = ''
    patchShebangs scripts applets
    substituteInPlace Makefile --replace-fail '&& /bin/pwd)' '&& pwd)'
  '';
  makeFlags = [
    "O=build"
    "ARCH=riscv"
    "CC=${sysroot}/cc"
    "HOSTCC=cc"
    "AR=${llvm}/bin/llvm-ar"
    "NM=${llvm}/bin/llvm-nm"
    "STRIP=${llvm}/bin/llvm-strip"
    "OBJCOPY=${llvm}/bin/llvm-objcopy"
    "OBJDUMP=${llvm}/bin/llvm-objdump"
    "KCONFIG_NOTIMESTAMP=1"
    "SOURCE_DATE_EPOCH=1"
  ];
  want = ../../linux/busybox.config;
  configurePhase = ''
    runHook preConfigure
    mkdir build
    # BusyBox's allnoconfig forgets KCONFIG_ALLCONFIG, so add ours afterwards.
    make $makeFlags allnoconfig
    grep -vxFf <(sed -n 's/^\(CONFIG_[A-Z0-9_]*\)=.*/# \1 is not set/p' $want) build/.config |
      grep -vE '^CONFIG_(FEATURE_EDITING_|FEATURE_COPYBUF|EXTRA_CFLAGS)' >merged
    grep '^CONFIG_' $want >>merged
    mv merged build/.config
    # Options that only now become visible take their defaults.
    make $makeFlags oldconfig < <(yes "")
    if grep '^CONFIG_' $want | grep -vxFf build/.config; then
      echo "kconfig dropped these"
      exit 1
    fi
    runHook postConfigure
  '';
  buildFlags = [ "busybox" ];
  enableParallelBuilding = true;
  installPhase = "install -D build/busybox -t $out";
  dontFixup = true;
}
