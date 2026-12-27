{ mkPackage, ubuntu }:

mkPackage {
  pname = "sed";
  version = "4.9";
  src = ubuntu "main/s/sed/sed_4.9.orig.tar.xz"
    "6e226b732e1cd739464ad6862bd1a1aba42d7982922da7a53519631d24975181";
}
