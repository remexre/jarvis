# One program for man, apropos and whatis, which needs no groff.
{ mkPackage, ubuntu, zlib, host, stdenv }:

let
  settings = [
    "PREFIX=/usr" "MANDIR=/usr/share/man" "BINM_PAGER=less" "MANPATH_DEFAULT=/usr/share/man:/usr/local/share/man"
    "MANPATH_BASE=/usr/share/man" "OSENUM=MANDOC_OS_OTHER" "UTF8_LOCALE=C.UTF-8" "LN='ln -sf'" "STATIC="
  ];
  source = {
    pname = "mandoc";
    version = "1.14.6";
    src = ubuntu "universe/m/mdocml/mdocml_1.14.6.orig.tar.gz"
      "8bf0d570f01e70a6e124884088870cbed7537f36328d512909eb10cd53179d9c";
  };
in
mkPackage (source // {
  gnu = false;
  libraries = [ zlib ];
  # What its configure would find out by running programs, for musl.
  preConfigure = ''
    {
      printf '%s\n' "''${settings[@]}" CC=$CC AR=$AR "CFLAGS='-O2 -D_GNU_SOURCE $CPPFLAGS'" "LDFLAGS=$LDFLAGS"
      printf 'HAVE_%s\n' WFLAG=1 ATTRIBUTE=1 CMSG=1 DIRENT_NAMLEN=0 ENDIAN=1 SYS_ENDIAN=0 EFTYPE=0 ERR=1 FTS=0 \
        FTS_COMPARE_CONST=0 GETLINE=1 GETSUBOPT=1 ISBLANK=1 LESS_T=1 MKDTEMP=1 MKSTEMPS=1 NANOSLEEP=1 NTOHL=1 \
        O_DIRECTORY=1 OHASH=0 PATH_MAX=1 PLEDGE=0 PROGNAME=0 REALLOCARRAY=1 RECALLOCARRAY=0 RECVMSG=1 \
        REWB_BSD=0 REWB_SYSV=1 SANDBOX_INIT=0 STRCASESTR=1 STRINGLIST=0 STRLCAT=1 STRLCPY=1 STRNDUP=1 \
        STRPTIME=1 STRSEP=1 STRTONUM=0 VASPRINTF=1 WCHAR=1
    } >configure.local
  '';
  inherit settings;
  installTargets = [ "base-install" ];
  # One that runs here, for the index of the pages: mkManual.
  passthru.host = stdenv.mkDerivation (source // {
    buildInputs = [ host.zlib ];
    preConfigure = "printf '%s\n' ${host.lib.escapeShellArgs settings} CC=cc >configure.local";
    buildFlags = [ "mandoc" ];
    enableParallelBuilding = true;
    installPhase = "install -D mandoc $out/bin/makewhatis";
  });
})
