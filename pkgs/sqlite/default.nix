# The shell, with everything that is optional but ICU, and the library.
{ mkPackage, ubuntu, readline, ncurses, tcl }:

mkPackage {
  pname = "sqlite";
  version = "3.46.1";
  src = ubuntu "main/s/sqlite3/sqlite3_3.46.1.orig.tar.xz"
    "d0cdd2ece271b29e7ce18095745d892517ee26d0f270065b3a25c2e9eb11639c";
  nativeBuildInputs = [ tcl ]; # puts its source into one file
  configureFlags = [
    "--disable-shared" "--enable-static" "--disable-tcl" "--enable-all"
    "--with-readline-lib=-L${readline}/lib -lreadline -L${ncurses}/lib -lncursesw"
    "--with-readline-inc=-I${readline}/include"
  ];
  outputs = [ "out" "dev" "man" ];
  postInstall = "install -Dm644 sqlite3.1 -t $root/usr/share/man/man1";
}
