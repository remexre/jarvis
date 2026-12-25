# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

# in_tree NAME: runs build_NAME in a copy of the source, sets-build/NAME, once, for those
# that don't build in another directory. It installs into root/ there.
in_tree() {
  local name=$1 want
  unpack "$name"
  want=$(cat "$sys/.ok" "$src/$name/.ok" 2>/dev/null; declare -f "build_$name")
  if [ "$(cat "$work/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  echo "   $name"
  rm -rf "${work:?}/$name"
  cp -r "$src/$name" "$work/$name"
  rm "$work/$name/.ok"
  : >"$work/$name.log"
  "build_$name"
  echo "$want" >"$work/$name/.ok"
}

build_zlib() {
  quiet zlib env -C "$work/zlib" CHOST="$triple" CC="$sys/cc" AR="$bin/llvm-ar" \
    RANLIB="$bin/llvm-ranlib" CFLAGS=-O2 ./configure --static --prefix=/usr
  quiet zlib make -C "$work/zlib" -j"$jobs" DESTDIR="$work/zlib/root" install
}

build_vim() {
  # What configure would find out by running programs.
  local known=(vim_cv_toupper_broken=no vim_cv_terminfo=yes vim_cv_tgetent=zero vim_cv_getcwd_broken=no
    vim_cv_stat_ignores_slash=no vim_cv_memmove_handles_overlap=yes vim_cv_timer_create=yes)
  quiet vim env -C "$work/vim" "${known[@]}" STRIP="$bin/llvm-strip" CC="$sys/cc" CFLAGS=-O2 \
    CPPFLAGS="-I$work/ncurses/root/usr/include" LDFLAGS="-L$work/ncurses/root/usr/lib" \
    ./configure --build=x86_64-pc-linux-gnu --host="$triple" --prefix=/usr \
    --with-features=huge --with-tlib=ncursesw --with-compiledby=jarvis \
    --disable-gui --without-x --without-wayland --disable-nls --disable-acl --disable-gpm \
    --disable-sysmouse --disable-selinux --disable-libsodium --disable-canberra
  # For :version, which has no use for the paths here.
  sed -i -E 's/^(\t-@echo .char_u \*all_[cl]flags = \(char_u \*\)")\$\(CC\).*(";)/\1cc\2/' "$work/vim/src/Makefile"
  quiet vim env SOURCE_DATE_EPOCH=1 make -C "$work/vim/src" -j"$jobs"
  quiet vim env SOURCE_DATE_EPOCH=1 make -C "$work/vim/src" -j1 DESTDIR="$work/vim/root" install
}

build_git() {
  local make=(make -C "$work/git" -j"$jobs" prefix=/usr DESTDIR="$work/git/root"
    CC="$sys/cc" AR="$bin/llvm-ar" CFLAGS="-O2" ZLIB_PATH="$work/zlib/root/usr"
    uname_S=Linux uname_M=riscv32 uname_R=7 uname_O=GNU/Linux
    NO_REGEX=NeedsStartEnd NO_OPENSSL=1 NO_CURL=1 NO_EXPAT=1 NO_GETTEXT=1 NO_PERL=1 NO_PYTHON=1
    NO_TCLTK=1 INSTALL_SYMLINKS=1 SKIP_DASHED_BUILT_INS=1)
  quiet git "${make[@]}"
  quiet git "${make[@]}" install
}

tools() {
  local curses=$work/ncurses/root/usr
  in_tree zlib
  in_tree vim
  gnu libevent --disable-shared --disable-openssl --disable-samples --disable-libevent-regress \
    --disable-debug-mode
  # It comes with what yacc makes, so there is no need of it.
  gnu tmux --sysconfdir=/usr/etc --with-TERM=tmux-256color YACC=false PKG_CONFIG=false \
    LIBEVENT_CORE_CFLAGS="-I$work/libevent/root/usr/include" \
    LIBEVENT_CORE_LIBS="$work/libevent/root/usr/lib/libevent_core.a" \
    LIBNCURSES_CFLAGS="-I$curses/include -I$curses/include/ncursesw" LIBNCURSES_LIBS="$curses/lib/libncursesw.a"
  in_tree git

  local d=$sets/tools rt=$sets/tools/share/vim/vim91 p
  rm -rf "$d"
  mkdir -p "$d"
  for p in vim tmux git; do
    (cd "$work/$p/root/usr" && tar -cf - --exclude=share/man .) | tar -C "$d" -xf -
  done
  ln -s vim "$d/bin/vi"
  # These come only with the translations.
  cp -r "$src/vim/runtime/keymap" "$rt/"
  # What needs a screen of pixels or is in another language, and vim's own tests.
  rm -rf "$d"/share/{applications,icons,bash-completion} "$rt"/{macros,tools,gvimrc_example.vim,evim.vim} \
    "$rt"/tutor/{README.*,tutor?.*,it,ru,sr,sv} "$rt"/spell/{en.ascii,en.latin1,he.vim,yi.vim}* "$rt"/{syntax,indent}/testdir \
    "$rt/syntax/generator"
  # What needs a network or Perl. The hooks are examples, which git would copy to each new repository.
  (cd "$d" && rm bin/{git-cvsserver,git-shell,scalar} \
    libexec/git-core/{scalar,git-shell,git-daemon,git-http-backend,git-imap-send} \
    libexec/git-core/git-{archimport,cvsexportcommit,cvsimport,cvsserver,instaweb,p4,send-email,svn,web--browse} \
    share/git-core/templates/hooks/*.sample)
  "$bin/llvm-strip" "$d"/bin/{vim,xxd,tmux,git} "$d/libexec/git-core/git-sh-i18n--envsubst"
}
