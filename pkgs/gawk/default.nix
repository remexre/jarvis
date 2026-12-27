{ mkPackage, ubuntu }:

mkPackage {
  pname = "gawk";
  version = "5.2.1";
  src = ubuntu "main/g/gawk/gawk_5.2.1.orig.tar.xz"
    "2337a0283b180ec1b9c727973a34781c6478b3ae9bcbdcca0a4dc49861d75a65";
  # Persistent memory needs 64-bit pointers.
  configureFlags = [ "--disable-extensions" "--disable-pma" "--without-mpfr" "--without-readline" ];
  # Ubuntu leaves out what these want, but not out of configure.
  postPatch = ''
    cp doc/gawk.1 .
    for d in doc awklib; do printf 'all install:\n' >$d/Makefile.in; done
  '';
  postInstall = ''
    install -Dm644 gawk.1 -t $root/usr/share/man/man1
    ln -s gawk.1 $root/usr/share/man/man1/awk.1
  '';
  drop = [ "libexec" "bin/gawk-*" "bin/gawkbug" "share/man/man1/gawkbug.1" ];
}
