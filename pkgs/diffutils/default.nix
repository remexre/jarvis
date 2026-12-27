{ mkPackage, ubuntu }:

mkPackage {
  pname = "diffutils";
  version = "3.10";
  src = ubuntu "main/d/diffutils/diffutils_3.10.orig.tar.xz"
    "90e5e93cc724e4ebe12ede80df1634063c7a855692685919bfe60b556c9bd09e";
}
