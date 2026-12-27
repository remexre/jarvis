{ mkPackage, ubuntu }:

mkPackage {
  pname = "mbedtls";
  version = "3.6.5";
  src = ubuntu "universe/m/mbedtls/mbedtls_3.6.5.orig.tar.bz2"
    "4a11f1777bb95bf4ad96721cac945a26e04bf19f57d905f241fe77ebeddf46d8";
  dontConfigure = true;
  # The generated files come with it, and their generators want Perl and Python.
  preBuild = ''
    cd library
    makeFlagsArray+=(GEN_FILES= "CC=$CC" "AR=$AR" "RL=$RANLIB" CFLAGS=-O2)
  '';
  buildFlags = [ "static" ];
  installPhase = ''
    mkdir -p $root/usr/{lib,include}
    cp *.a $root/usr/lib/
    cp -r ../include/{mbedtls,psa} $root/usr/include/
  '';
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
}
