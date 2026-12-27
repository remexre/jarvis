{ mkPackage, fetchurl, ncurses, libevent }:

mkPackage {
  pname = "tmux";
  version = "3.8a";
  src = fetchurl {
    url = "https://github.com/tmux/tmux/releases/download/3.8a/tmux-3.8a.tar.gz";
    sha256 = "fabf29af2d69e2760f3d07aed912f281907290a25ec4459e31e4b8cff154d0c9";
  };
  patches = [ ./tmux.patch ];
  configureFlags = [
    "--sysconfdir=/usr/etc" "--with-TERM=tmux-256color"
    "YACC=false" # it comes with what that makes
    "PKG_CONFIG=false"
    "LIBEVENT_CORE_CFLAGS=-I${libevent}/include" "LIBEVENT_CORE_LIBS=${libevent}/lib/libevent_core.a"
    "LIBNCURSES_CFLAGS=-I${ncurses}/include -I${ncurses}/include/ncursesw" "LIBNCURSES_LIBS=${ncurses}/lib/libncursesw.a"
  ];
}
