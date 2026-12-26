# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

# What its configure would find out by running programs, for musl.
mandoc_known="WFLAG=1 ATTRIBUTE=1 CMSG=1 DIRENT_NAMLEN=0 ENDIAN=1 SYS_ENDIAN=0 EFTYPE=0 ERR=1 FTS=0
  FTS_COMPARE_CONST=0 GETLINE=1 GETSUBOPT=1 ISBLANK=1 LESS_T=1 MKDTEMP=1 MKSTEMPS=1 NANOSLEEP=1 NTOHL=1
  O_DIRECTORY=1 OHASH=0 PATH_MAX=1 PLEDGE=0 PROGNAME=0 REALLOCARRAY=1 RECALLOCARRAY=0 RECVMSG=1
  REWB_BSD=0 REWB_SYSV=1 SANDBOX_INIT=0 STRCASESTR=1 STRINGLIST=0 STRLCAT=1 STRLCPY=1 STRNDUP=1
  STRPTIME=1 STRSEP=1 STRTONUM=0 VASPRINTF=1 WCHAR=1"

build_mandoc() {
  local settings=(PREFIX=/usr MANDIR=/usr/share/man BINM_PAGER=less "MANPATH_DEFAULT=/usr/share/man:/usr/local/share/man"
    "MANPATH_BASE=/usr/share/man" OSENUM=MANDOC_OS_OTHER UTF8_LOCALE=C.UTF-8 "LN='ln -sf'" STATIC=)
  # One that runs here, to make the index of the pages.
  cp -r "$work/mandoc" "$work/mandoc-here"
  printf '%s\n' "${settings[@]}" CC=cc >"$work/mandoc-here/configure.local"
  quiet mandoc env -C "$work/mandoc-here" ./configure
  quiet mandoc make -C "$work/mandoc-here" -j"$jobs" mandoc
  mv "$work/mandoc-here" "$work/mandoc/here"

  printf '%s\n' "${settings[@]}" CC="$sys/cc" AR="$bin/llvm-ar" "CFLAGS='-O2 -D_GNU_SOURCE -I$work/zlib/root/usr/include'" "LDFLAGS=-L$work/zlib/root/usr/lib" $(printf 'HAVE_%s ' $mandoc_known) >"$work/mandoc/configure.local"
  quiet mandoc env -C "$work/mandoc" ./configure
  quiet mandoc make -C "$work/mandoc" -j"$jobs" DESTDIR="$work/mandoc/root" base-install
}

man() {
  in_tree zlib
  in_tree mandoc
  collect man mandoc
  install "$work/mandoc/here/mandoc" "$OUT/man/makewhatis"
  # Ubuntu's sources are without these two, for the sake of their licenses.
  unpack git-man
  unpack make-man
  pages git "$src"/{git,make}-man/usr/share/man
  # And of commands of git that linux/sets/tools.sh leaves out.
  rm "$OUT"/man/git/man1/{scalar,gmake,make-first-existing-target}.*
  rm "$OUT"/man/git/man1/git-{shell,daemon,http-backend,imap-send,instaweb,web--browse}.*
}
