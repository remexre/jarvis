# gdb that runs in the guest and debugs purecap programs there: the CHERI Alliance's, with
# gdb.patch. docs/debugging.md. With it come a program to try it on, and its tests.
{ mkPackage, sources, target, stdenv, lib, ncurses, gmp, mpfr, libcxx, bison, flex }:

let
  off = map (p: "--disable-${p}") [
    "binutils" "gas" "ld" "gold" "gprof" "gprofng" "sim" "gdbserver" "libctf" "nls" "werror" "shared"
  ] ++ map (p: "--without-${p}") [
    "python" "guile" "expat" "debuginfod" "lzma" "zstd" "xxhash" "intel-pt" "babeltrace"
  ];
in
mkPackage {
  pname = "gdb";
  version = "cheri-${builtins.substring 0 7 sources.guest-gdb.rev}";
  src = sources.guest-gdb;
  patches = [ ./gdb.patch ];
  nativeBuildInputs = [ bison flex ];
  libraries = [ ncurses ];
  gnu = false;
  CFLAGS = "-O2 -std=gnu17 -I${ncurses}/include -Wno-cheri-capability-misuse";
  LDFLAGS = "-L${libcxx}/lib -Wl,--image-base=0x100000";
  # It is several packages, which want to be built outside of the source.
  preConfigure = ''
    export MAKEINFO=true CXX=${libcxx.cxx}/bin/c++
    export CXXFLAGS="-O2 -fforce-enable-int128 -I${ncurses}/include -Wno-cheri-capability-misuse"
    mkdir build
    cd build
  '';
  configureScript = "../configure";
  configureFlags = [
    "--build=${stdenv.buildPlatform.config}" "--host=${target}" "--target=${target}" "--prefix=/usr"
    "--enable-tui" "--with-curses" "--with-gmp=${gmp}" "--with-mpfr=${mpfr}"
  ] ++ off;
  buildFlags = [ "all-gdb" ];
  example = lib.fileset.toSource {
    root = ../../linux;
    fileset = lib.fileset.unions [ ../../linux/gdb/check.sh ../../linux/gdb/list.c ../../linux/gdb/ptracetest.c ../../linux/cheri/starttest.c ];
  };
  installPhase = ''
    install -D gdb/gdb -t $root/usr/bin
    install -D $example/gdb/check.sh $root/usr/bin/gdbcheck
    # The second has to be on a disk, and here is where the disk for tests is.
    for p in gdb/ptracetest cheri/starttest; do
      cp $example/$p.c .
      $CC $CFLAGS -Wall -o $root/usr/bin/''${p##*/} ''${p##*/}.c
    done
    # A program to try it on, with its source, and with symbols.
    ex=/usr/share/gdb/example
    install -Dm644 $example/gdb/list.c -t $root$ex
    (cd $root$ex && $CC -g -O0 -Wall -ffile-prefix-map="$PWD=$ex" -o list list.c)
  '';
  outputs = [ "out" ];
  keep = [ "bin" "share/gdb" ];
}
