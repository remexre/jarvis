# A kernel for the v1 board: `configs`, one after the other, on allnoconfig.
{
  stdenv, bc, bison, flex, perl, python3,
  llvm, name, src, configs, patches ? [ ],
  # What scripts/setlocalversion adds in a git checkout that isn't a release.
  localVersion ? "",
}:

stdenv.mkDerivation {
  inherit name src configs patches;
  nativeBuildInputs = [ bc bison flex perl python3 ];
  postPatch = "patchShebangs scripts arch/riscv";
  makeFlags = [
    "ARCH=riscv"
    "LLVM=${llvm}/bin/"
    "O=build"
    "HOSTCC=cc"
    "HOSTCXX=c++"
    "HOSTLD=ld"
    "HOSTAR=ar"
    "KBUILD_BUILD_TIMESTAMP=2026-12-25"
    "KBUILD_BUILD_USER=jarvis"
    "KBUILD_BUILD_HOST=jarvis"
    "LOCALVERSION=${localVersion}"
  ];
  configurePhase = ''
    runHook preConfigure
    cat $configs >kconfig
    make $makeFlags KCONFIG_ALLCONFIG=$PWD/kconfig allnoconfig
    # Every option asked for must have survived.
    if grep '^CONFIG_' kconfig | grep -vxFf build/.config; then
      echo "kconfig dropped these"
      exit 1
    fi
    runHook postConfigure
  '';
  buildFlags = [ "Image" ];
  enableParallelBuilding = true;
  installPhase = ''
    install -Dm644 build/arch/riscv/boot/Image build/System.map -t $out
    install -m644 build/.config $out/config
  '';
  dontFixup = true;
}
