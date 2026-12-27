{ mkPackage, ubuntu, gmp }:

mkPackage {
  pname = "mpfr";
  version = "4.2.1";
  src = ubuntu "main/m/mpfr4/mpfr4_4.2.1.orig.tar.xz"
    "277807353a6726978996945af13e52829e3abd7a9a5b7fb2793894e18f1fcbb2";
  configureFlags = [ "--disable-shared" "--with-gmp=${gmp}" ];
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/!(*.a)" ];
}
