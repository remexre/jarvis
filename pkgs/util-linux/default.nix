# su, login and so on are shadow's.
{ mkPackage, ubuntu, ncurses, bison, flex }:

mkPackage {
  pname = "util-linux";
  version = "2.41.3";
  src = ubuntu "main/u/util-linux/util-linux_2.41.3.orig.tar.xz"
    "3330d873f0fceb5560b89a7dc14e4f3288bbd880e96903ed9b50ec2b5799e58b";
  nativeBuildInputs = [ bison flex ];
  postPatch = "patchShebangs tools/all_*";
  libraries = [ ncurses ];
  CFLAGS = "-O2 -Wno-cheri-capability-misuse -ffunction-sections -fdata-sections";
  LDFLAGS = "-Wl,--gc-sections";
  configureFlags = [
    # It would put some into /bin, if it were not told.
    "--bindir=/usr/bin" "--sbindir=/usr/sbin" "--disable-shared" "--enable-static"
    "--disable-su" "--disable-runuser" "--disable-login" "--disable-nologin" "--disable-sulogin"
    "--disable-chfn-chsh" "--disable-newgrp" "--disable-vipw" "--disable-liblastlog2" "--disable-pam-lastlog2"
    "--disable-makeinstall-chown" "--disable-makeinstall-setuid" "--disable-asciidoc" "--disable-poman"
    "--disable-bash-completion" "--disable-use-tty-group"
    "--without-systemd" "--without-udev" "--without-python" "--without-cap-ng" "--without-selinux" "--without-audit"
    "--without-libmagic" "--without-readline" "--without-econf" "--without-cryptsetup" "--without-user" "--with-ncursesw"
    "PKG_CONFIG=false" "NCURSESW6_CONFIG=false" "NCURSESW5_CONFIG=false"
  ];
}
