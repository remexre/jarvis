# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

util-linux() {
  local curses=$work/ncurses/root/usr
  # Two scripts of its build ask for /bin/bash.
  unpack util-linux
  sed -i "1s,^#!/bin/bash,#!$BASH," "$src"/util-linux/tools/all_*
  # su, login and so on are shadow's. And it would put some into /bin, if it were not told.
  gnu util-linux --bindir=/usr/bin --sbindir=/usr/sbin --disable-shared --enable-static \
    --disable-su --disable-runuser --disable-login --disable-nologin --disable-sulogin \
    --disable-chfn-chsh --disable-newgrp --disable-vipw --disable-liblastlog2 --disable-pam-lastlog2 \
    --disable-makeinstall-chown --disable-makeinstall-setuid --disable-asciidoc --disable-poman \
    --disable-bash-completion --disable-use-tty-group \
    --without-systemd --without-udev --without-python --without-cap-ng --without-selinux --without-audit \
    --without-libmagic --without-readline --without-econf --without-cryptsetup --without-user --with-ncursesw \
    PKG_CONFIG=false NCURSESW6_CONFIG=false NCURSESW5_CONFIG=false \
    CPPFLAGS="-I$curses/include -I$curses/include/ncursesw -ffunction-sections -fdata-sections" LDFLAGS="-L$curses/lib -Wl,--gc-sections"
  collect util-linux util-linux
}
