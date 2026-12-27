{ mkPackage, ubuntu }:

mkPackage {
  pname = "grep";
  version = "3.11";
  src = ubuntu "main/g/grep/grep_3.11.orig.tar.xz"
    "1db2aedde89d0dea42b16d9528f894c8d15dae4e190b59aecc78f5a951276eab";
  configureFlags = [ "--disable-perl-regexp" ];
}
