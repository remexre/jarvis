# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

base() {
  # Terminal descriptions are compiled into ncurses, so there is no terminfo to load.
  gnu ncurses --without-cxx --without-cxx-binding --without-ada --without-manpages \
    --without-tests --without-debug --without-progs --enable-widec --disable-db-install \
    --with-fallbacks=xterm-256color,xterm,vt100,vt220,linux,screen-256color,tmux-256color
  # Its build leaves them out, and says nothing, if this machine has no tic and infocmp.
  grep -q tmux "$work/ncurses/ncurses/fallback.c" || { echo "ncurses has no terminals: is tic on PATH?" >&2; return 1; }
  for l in ncurses curses; do ln -sf libncursesw.a "$work/ncurses/root/usr/lib/lib$l.a"; done
  local curses=(CPPFLAGS="-I$work/ncurses/root/usr/include -I$work/ncurses/root/usr/include/ncursesw"
    LDFLAGS="-L$work/ncurses/root/usr/lib")
  # Its generators for the build machine are not C23, which new compilers take them for.
  # The two files in /etc are where Gentoo has them: linux/etc/bash.
  gnu bash CC_FOR_BUILD="cc -std=gnu17" --without-bash-malloc --with-curses \
    CPPFLAGS="${curses[0]#*=} -DSYS_BASHRC='\"/etc/bash/bashrc\"' -DSYS_BASH_LOGOUT='\"/etc/bash/bash_logout\"'" "${curses[1]}" \
    bash_cv_termcap_lib=libncursesw bash_cv_func_sigsetjmp=present bash_cv_getcwd_malloc=yes \
    bash_cv_job_control_missing=present bash_cv_sys_named_pipes=present bash_cv_wcontinued_broken=no \
    ac_cv_func_strtoimax=yes bash_cv_func_strtoimax=no bash_cv_printf_a_format=yes bash_cv_unusable_rtsigs=no
  gnu coreutils --enable-single-binary=symlinks --without-libgmp --without-openssl
  gnu make --without-guile
  gnu findutils
  gnu diffutils
  gnu patch
  gnu sed
  gnu grep --disable-perl-regexp
  gnu gawk --disable-extensions --disable-pma --without-mpfr --without-readline
  gnu less "${curses[@]}"

  rm -rf "$sets/base"
  mkdir -p "$sets/base"
  for p in bash coreutils make findutils diffutils patch sed grep gawk less; do
    (cd "$work/$p/root/usr" && tar -cf - --exclude='share/*' --exclude=include --exclude=lib .) |
      tar -C "$sets/base" -xf -
  done
  rm -rf "$sets/base"/{share,libexec/awk,etc} "$sets/base"/bin/{bashbug,gawk-*,gawkbug,updatedb}
  pages base "$work"/{bash,coreutils,findutils,diffutils,patch,sed,grep,less}/root/usr/share/man
  rm "$OUT"/man/base/man1/{bashbug,updatedb}.1
  cp "$src/gawk/doc/gawk.1" "$OUT/man/base/man1/"
  ln -s gawk.1 "$OUT/man/base/man1/awk.1"
  find "$sets/base/bin" -type f -size +64k -exec "$bin/llvm-strip" {} +
}
