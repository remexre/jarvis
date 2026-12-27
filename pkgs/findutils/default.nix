{ mkPackage, ubuntu }:

mkPackage {
  pname = "findutils";
  version = "4.9.0";
  src = ubuntu "main/f/findutils/findutils_4.9.0.orig.tar.xz"
    "a2bfb8c09d436770edc59f50fa483e785b161a3b7b9d547573cb08065fd462fe";
  drop = [ "bin/updatedb" "share/man/man1/updatedb.1" ];
}
