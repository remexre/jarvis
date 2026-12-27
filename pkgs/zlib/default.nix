{ mkPackage, ubuntu, target }:

mkPackage {
  pname = "zlib";
  version = "1.3.1";
  src = ubuntu "main/z/zlib/zlib_1.3.dfsg+really1.3.1.orig.tar.gz"
    "60dd315c07f616887caa029408308a018ace66e3d142726a97db164b3b8f69fb";
  gnu = false;
  preConfigure = "export CHOST=${target}";
  configureFlags = [ "--static" "--prefix=/usr" ];
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/pkgconfig" ];
}
