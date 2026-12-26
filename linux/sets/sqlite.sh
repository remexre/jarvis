# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

sqlite() {
  local curses=$work/ncurses/root/usr d=$sets/sqlite-dev
  gnu readline --disable-shared --enable-static --with-curses CPPFLAGS="-I$curses/include -I$curses/include/ncursesw"
  # Its own configure runs programs that it builds, and tclsh, to put its source into one file.
  gnu sqlite --disable-shared --enable-static --disable-tcl --enable-all --with-readline-lib="-L$work/readline/root/usr/lib -lreadline -L$curses/lib -lncursesw" \
    --with-readline-inc="-I$work/readline/root/usr/include"
  collect sqlite sqlite
  install -Dm644 "$src/sqlite/sqlite3.1" -t "$OUT/man/sqlite/man1"
  # For programs of one's own. On the disk with the compiler.
  rm -rf "$d"
  mkdir -p "$d"/{include,lib}
  cp "$work/sqlite/root/usr/include"/sqlite3{,ext}.h "$d/include/"
  cp "$work/sqlite/root/usr/lib/libsqlite3.a" "$d/lib/"
}
