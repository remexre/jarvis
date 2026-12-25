# shellcheck shell=bash
# A step of scripts/build-sets.sh.

# unpack NAME: a tarball of linux/sets/sources.list, from the Ubuntu archive's pool, into
# $src/NAME, once.
unpack() {
  local name=$1 sum path file
  read -r _ sum path < <(grep "^$name " linux/sets/sources.list)
  file=$OUT/dl/${path##*/}
  if [ "$(cat "$src/$name/.ok" 2>/dev/null)" = "$sum" ]; then return; fi
  if [ ! -e "$file" ]; then
    curl -fL --no-progress-meter "http://archive.ubuntu.com/ubuntu/pool/$path" -o "$file.part"
    mv "$file.part" "$file"
  fi
  echo "$sum  $file" | sha256sum --check --quiet
  rm -rf "${src:?}/$name" "${work:?}/$name"
  mkdir -p "$src/$name"
  tar -C "$src/$name" --strip-components=1 --no-same-owner -xf "$file"
  # Gnulib's reads whole words, past the end of the string.
  find "$src/$name" -name rawmemchr.c -exec cp linux/sets/rawmemchr.c {} \;
  # Debian leaves the manuals out of these, but not out of configure.
  case $name in
    make) no_doc make/doc; touch "$src/make/doc/make.1" ;;
    gawk) no_doc gawk/doc; no_doc gawk/awklib ;;
    gmp) no_doc gmp/doc ;;
  esac
  echo "$sum" >"$src/$name/.ok"
}
no_doc() {
  mkdir -p "$src/$1"
  printf 'all install:\n' >"$src/$1/Makefile.in"
}

# gnu NAME [OPTION]...: configure, make and install a package into sets-build/NAME/root.
gnu() {
  local name=$1 want
  shift
  unpack "$name"
  want=$(cat "$sys/.ok" "$src/$name/.ok" 2>/dev/null; echo "$@"; declare -f gnu)
  if [ "$(cat "$work/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  echo "   $name"
  rm -rf "${work:?}/$name"
  mkdir -p "$work/$name"
  : >"$work/$name.log"
  # Cross compiling, configure cannot run anything. It guesses well for musl. The
  # packages use <stdckdint.h> with bool, which clang refuses, or their own.
  quiet "$name" env -C "$work/$name" FORCE_UNSAFE_CONFIGURE=1 "$src/$name/configure" \
    --build=x86_64-pc-linux-gnu --host="$triple" --prefix=/usr --disable-nls \
    CC="$sys/cc" AR="$bin/llvm-ar" RANLIB="$bin/llvm-ranlib" STRIP="$bin/llvm-strip" \
    CFLAGS="-O2 -Wno-cheri-capability-misuse" ac_cv_header_stdckdint_h=no "$@"
  quiet "$name" make -C "$work/$name" -j"$jobs" MAKEINFO=true
  quiet "$name" make -C "$work/$name" DESTDIR="$work/$name/root" MAKEINFO=true install
  echo "$want" >"$work/$name/.ok"
}

base() {
  # Terminal descriptions are compiled into ncurses, so there is no terminfo to load.
  # Without these programs its configure leaves them out and goes on.
  type -P tic infocmp >/dev/null || { echo "need tic and infocmp, of ncurses" >&2; return 1; }
  gnu ncurses --without-cxx --without-cxx-binding --without-ada --without-manpages \
    --without-tests --without-debug --without-progs --enable-widec --disable-db-install \
    --with-fallbacks=xterm-256color,xterm,vt100,vt220,linux,screen-256color,tmux-256color
  for l in ncurses curses; do ln -sf libncursesw.a "$work/ncurses/root/usr/lib/lib$l.a"; done
  local curses=(CPPFLAGS="-I$work/ncurses/root/usr/include -I$work/ncurses/root/usr/include/ncursesw"
    LDFLAGS="-L$work/ncurses/root/usr/lib")
  # Its generators for the build machine are not C23, which new compilers take them for.
  gnu bash CC_FOR_BUILD="cc -std=gnu17" --without-bash-malloc --with-curses "${curses[@]}" \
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
  find "$sets/base/bin" -type f -size +64k -exec "$bin/llvm-strip" {} +
}
