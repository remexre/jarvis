# Terminal descriptions are compiled into it, so there is no terminfo to load.
{ mkPackage, ubuntu, host }:

mkPackage {
  pname = "ncurses";
  version = "6.4";
  src = ubuntu "main/n/ncurses/ncurses_6.4+20240113.orig.tar.gz"
    "37a12a0f8ae2605012c9a164dd286b0cfa02b51b5055836d09eb3d597fc351b1";
  nativeBuildInputs = [ host.ncurses ]; # its tic and infocmp make those
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/!(*.a)" ];
  configureFlags = [
    "--without-cxx" "--without-cxx-binding" "--without-ada" "--without-manpages" "--without-tests"
    "--without-debug" "--without-progs" "--enable-widec" "--disable-db-install"
    "--with-fallbacks=xterm-256color,xterm,vt100,vt220,linux,screen-256color,tmux-256color"
  ];
  # Without tic and infocmp it leaves them out, and says nothing.
  postBuild = "grep -q tmux ncurses/fallback.c";
  postInstall = "for l in ncurses curses; do ln -sf libncursesw.a $root/usr/lib/lib$l.a; done";
}
