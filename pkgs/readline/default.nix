{ mkPackage, ubuntu, ncurses }:

mkPackage {
  pname = "readline";
  version = "8.3";
  src = ubuntu "main/r/readline/readline_8.3.orig.tar.gz"
    "fe5383204467828cd495ee8d1d3c037a7eba1389c22bc6a041f627976f9061cc";
  libraries = [ ncurses ];
  configureFlags = [ "--disable-shared" "--enable-static" "--with-curses" ];
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/pkgconfig" ];
}
