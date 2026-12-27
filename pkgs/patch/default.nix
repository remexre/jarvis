{ mkPackage, ubuntu }:

mkPackage {
  pname = "patch";
  version = "2.7.6";
  src = ubuntu "main/p/patch/patch_2.7.6.orig.tar.xz"
    "ac610bda97abe0d9f6b7c963255a11dcb196c25e337c61f94e4778d632f1d8fd";
}
