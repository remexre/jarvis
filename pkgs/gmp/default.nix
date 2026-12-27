{ mkPackage, ubuntu }:

mkPackage {
  pname = "gmp";
  version = "6.3.0";
  src = ubuntu "main/g/gmp/gmp_6.3.0+dfsg.orig.tar.xz"
    "bd2966e6d277f79328e894a5a9f3ba3fbf2ed2be81def5f48623e30c23fb1572";
  # Ubuntu leaves out the manual, but not out of configure.
  postPatch = "mkdir -p doc; printf 'all install:\\n' >doc/Makefile.in";
  configureFlags = [ "--disable-assembly" "--disable-shared" ];
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/!(*.a)" ];
}
