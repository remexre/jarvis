# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

build_opendoas() {
  # `persist` in doas.conf keeps its notes in /run/doas.
  quiet opendoas env -C "$work/opendoas" CC="$sys/cc" sh ./configure --build=x86_64-pc-linux-gnu \
    --host="$triple" --prefix=/usr --without-pam --with-shadow --with-timestamp
  quiet opendoas make -C "$work/opendoas" -j"$jobs" CC="$sys/cc" YACC="bison -y"
  install -D "$work/opendoas/doas" -t "$work/opendoas/root/usr/bin"
  install -Dm644 "$work/opendoas/doas.1" -t "$work/opendoas/root/usr/share/man/man1"
  install -Dm644 "$work/opendoas/doas.conf.5" -t "$work/opendoas/root/usr/share/man/man5"
}

accounts() {
  in_tree opendoas
  # Which of these are set-user-id is for linux/sets/disks.sh to say. Nix lets nobody make such a file.
  MAKEFLAGS=suidperms=755 gnu shadow --sysconfdir=/etc --disable-shared --without-libpam --without-selinux --without-audit \
    --without-acl --without-attr --without-btrfs --without-nscd --without-sssd --without-libbsd --without-tcb \
    --disable-logind --disable-subordinate-ids --with-sha-crypt --with-bcrypt --without-yescrypt

  local d=$sets/accounts p
  rm -rf "$d"
  mkdir -p "$d"
  for p in opendoas shadow; do
    (cd "$work/$p/root/usr" && tar -cf - bin $([ $p = opendoas ] || echo sbin)) | tar -C "$d" -xf -
  done
  # coreutils has groups, and there is nobody to log out.
  rm -f "$d"/bin/groups "$d"/sbin/logoutd
  # The pages are in shadow's source, and its configure would make them again.
  pages accounts "$work/opendoas/root/usr/share/man" "$src/shadow/man"
  rm "$OUT"/man/accounts/man[158]/{getsubids,newgidmap,newuidmap,limits,login.access,porttime,suauth,subgid,subuid,lastlog,logoutd,sulogin}.*
  "$bin/llvm-strip" "$d"/bin/doas
  find "$d" -type f -size +16k -exec "$bin/llvm-strip" {} +
}
