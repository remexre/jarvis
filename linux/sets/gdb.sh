# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

# gdb that runs in the guest and debugs purecap programs there: the CHERI Alliance's,
# with linux/sets/gdb.patch, and the two libraries that it needs. See docs/debugging.md.
gdb_commit=84174c23d9efe48e69c7aefb2b0c9a3250ceec4b

gdb_source() {
  gdb_src=${GDB_SOURCE:-$src/gdb}
  if [ -n "${GDB_SOURCE:-}" ]; then return; fi
  local want
  want="$gdb_commit $(sha256sum <linux/sets/gdb.patch)"
  if [ "$(cat "$gdb_src/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  if [ ! -d "$gdb_src/.git" ]; then
    git init -q "$gdb_src"
    git -C "$gdb_src" remote add origin https://github.com/CHERI-Alliance/gdb
  fi
  git -C "$gdb_src" cat-file -e "$gdb_commit" 2>/dev/null ||
    git -C "$gdb_src" fetch -q --depth 1 origin "$gdb_commit"
  git -C "$gdb_src" checkout -q -f "$gdb_commit"
  git -C "$gdb_src" clean -qfdx
  git -C "$gdb_src" apply --whitespace=nowarn "$root/linux/sets/gdb.patch"
  echo "$want" >"$gdb_src/.ok"
}

gdb() {
  gnu gmp --disable-assembly --disable-shared
  gnu mpfr --disable-shared --with-gmp="$work/gmp/root/usr"
  rm -f "$work"/{gmp,mpfr}/root/usr/lib/*.la   # libtool would look where they say
  gdb_source
  local want
  want=$(cat "$sys/.ok" "$cxx/.ok" 2>/dev/null; echo "$gdb_commit"; cat linux/sets/gdb.patch; declare -f build_gdb)
  if [ "$(cat "$work/gdb/.ok" 2>/dev/null)" != "$want" ]; then
    echo "   gdb"
    build_gdb
    echo "$want" >"$work/gdb/.ok"
  fi

  local d=$sets/gdb ex=/usr/share/gdb/example
  rm -rf "$d"
  mkdir -p "$d/bin" "$d/${ex#/usr/}"
  "$bin/llvm-strip" -o "$d/bin/gdb" "$work/gdb/gdb/gdb"
  cp linux/gdb/check.sh "$d/bin/gdbcheck"
  chmod +x "$d/bin/gdbcheck"
  "$sys/cc" -O2 -Wall -Wno-cheri-capability-misuse -o "$d/bin/ptracetest" linux/gdb/ptracetest.c
  # This one has to be on a disk, and here is where the disk for tests is.
  "$sys/cc" -O2 -Wall -Wno-cheri-capability-misuse -o "$d/bin/starttest" linux/cheri/starttest.c
  "$bin/llvm-strip" "$d/bin/starttest"
  # A program to try it on, with its source.
  cp linux/gdb/list.c "$d/${ex#/usr/}/"
  (cd linux/gdb && "$sys/cc" -g -O0 -Wall -ffile-prefix-map="$PWD=$ex" -o "$d/${ex#/usr/}/list" list.c)
}

build_gdb() {
  local curses=$work/ncurses/root/usr off
  : >"$work/gdb.log"
  rm -rf "${work:?}/gdb"
  mkdir -p "$work/gdb"
  off=(--disable-{binutils,gas,ld,gold,gprof,gprofng,sim,gdbserver,libctf,nls,werror,shared}
    --without-{python,guile,expat,debuginfod,lzma,zstd,xxhash,intel-pt,babeltrace})
  quiet gdb env -C "$work/gdb" MAKEINFO=true "$gdb_src/configure" \
    --build=x86_64-pc-linux-gnu --host="$triple" --target="$triple" --prefix=/usr "${off[@]}" \
    --enable-tui --with-curses --with-gmp="$work/gmp/root/usr" --with-mpfr="$work/mpfr/root/usr" \
    CC="$sys/cc" CXX="$cxx/c++" AR="$bin/llvm-ar" RANLIB="$bin/llvm-ranlib" NM="$bin/llvm-nm" \
    STRIP="$bin/llvm-strip" CC_FOR_BUILD=cc CXX_FOR_BUILD=c++ \
    CFLAGS="-O2 -std=gnu17 -I$curses/include -Wno-cheri-capability-misuse" \
    CXXFLAGS="-O2 -fforce-enable-int128 -I$curses/include -Wno-cheri-capability-misuse" \
    LDFLAGS="-L$curses/lib -L$cxx/lib -Wl,--image-base=0x100000"
  quiet gdb make -C "$work/gdb" -j"$jobs" all-gdb MAKEINFO=true
}
