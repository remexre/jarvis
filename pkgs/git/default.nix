{ mkPackage, ubuntu, ubuntu-files, zlib }:

mkPackage {
  pname = "git";
  version = "2.53.0";
  src = ubuntu "main/g/git/git_2.53.0.orig.tar.xz"
    "5818bd7d80b061bbbdfec8a433d609dc8818a05991f731ffc4a561e2ca18c653";
  dontConfigure = true;
  makeFlags = [
    "prefix=/usr" "CC=$(GUEST_SYSROOT)/cc" "AR=$(GUEST_LLVM)/llvm-ar" "CFLAGS=-O2" "ZLIB_PATH=${zlib}"
    "uname_S=Linux" "uname_M=riscv32" "uname_R=7" "uname_O=GNU/Linux"
    "NO_REGEX=NeedsStartEnd" "NO_OPENSSL=1" "NO_CURL=1" "NO_EXPAT=1" "NO_GETTEXT=1" "NO_PERL=1" "NO_PYTHON=1"
    "NO_TCLTK=1" "INSTALL_SYMLINKS=1" "SKIP_DASHED_BUILT_INS=1"
  ];
  # The source comes without its manual made.
  postInstall = ''
    mkdir -p $root/usr/share/man
    cp -r --no-preserve=mode ${ubuntu-files "main/g/git/git-man_2.53.0-1ubuntu1_all.deb"
      "cc2870c52d3d6845bd792e861930dd6afc5fe165edb0c8c3700332c3bfbd666e"}/share/man/. $root/usr/share/man/
  '';
  keep = [ "bin" "libexec" "share/git-core" ];
  # What needs a network or Perl. The hooks are examples, which git would copy to each new repository.
  drop = [
    "bin/@(git-cvsserver|git-shell|scalar)"
    "libexec/git-core/@(scalar|git-shell|git-daemon|git-http-backend|git-imap-send)"
    "libexec/git-core/git-@(archimport|cvsexportcommit|cvsimport|cvsserver|instaweb|p4|send-email|svn|web--browse)"
    "share/git-core/templates/hooks/*.sample"
    "share/man/man1/scalar.*" "share/man/man1/git-@(shell|daemon|http-backend|imap-send|instaweb|web--browse).*"
  ];
}
