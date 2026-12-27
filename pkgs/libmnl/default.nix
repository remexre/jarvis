{ mkPackage, ubuntu }:

mkPackage {
  pname = "libmnl";
  version = "1.0.5";
  src = ubuntu "main/libm/libmnl/libmnl_1.0.5.orig.tar.bz2"
    "274b9b919ef3152bfb3da3a13c950dd60d6e2bcd54230ffeca298d03b40d0525";
  configureFlags = [ "--disable-shared" "--enable-static" ];
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/!(*.a)" ];
}
