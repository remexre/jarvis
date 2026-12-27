{ mkPackage, ubuntu, ubuntu-files }:

mkPackage {
  pname = "make";
  version = "4.4.1";
  src = ubuntu "main/m/make-dfsg/make-dfsg_4.4.1.orig.tar.xz"
    "3b16b00ea1079af9f8096bbc71ff7cc00c249fc6a862003da3c42308a0adb0fe";
  configureFlags = [ "--without-guile" ];
  # For the sake of its license, Ubuntu's source is without the manual, but not its configure.
  postPatch = ''
    mkdir -p doc
    printf 'all install:\n' >doc/Makefile.in
    touch doc/make.1
  '';
  postInstall = ''
    rm $root/usr/share/man/man1/make.1
    cp -r --no-preserve=mode ${ubuntu-files "main/m/make-dfsg/make_4.4.1-3_amd64.deb"
      "a86f39d57a32b7c919c0ad721fc2f17ab533a42fda348c8d81a4eea1577a014f"}/share/man/. $root/usr/share/man/
  '';
  drop = [ "share/man/man1/gmake.*" "share/man/man1/make-first-existing-target.*" ];
}
