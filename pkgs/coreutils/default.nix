{ mkPackage, ubuntu }:

mkPackage {
  pname = "coreutils";
  version = "9.4";
  src = ubuntu "main/c/coreutils/coreutils_9.4.orig.tar.xz"
    "ea613a4cf44612326e917201bbbcdfbd301de21ffc3b59b6e5c07e040b275e52";
  configureFlags = [ "--enable-single-binary=symlinks" "--without-libgmp" "--without-openssl" ];
  # shadow has one too.
  drop = [ "bin/groups" "share/man/man1/groups.1" ];
}
