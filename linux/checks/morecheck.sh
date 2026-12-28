#!/usr/bin/bash
# Checks util-linux, iproute2, curl, SQLite, file and man, which are on the disk called
# tools after the others: runs in the guest as `user`, as morecheck, with some of the names
# below, or all.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
dir=${DIR:-/tmp}/morecheck
rm -rf "$dir"; mkdir -p "$dir"; cd "$dir" || exit 1

check_file() {
  printf '#!/bin/sh\n' >script; echo hi | gzip >packed; : >empty; ln -s script link
  ok "$(file -b script packed empty link /usr/bin/bash | cut -d, -f1 | paste -sd'|')" \
    "POSIX shell script|gzip compressed data|empty|symbolic link to script|ELF 32-bit LSB executable" "file"
  ok "$(file -b --mime-type script; echo '{"a": [1]}' | file -b -)" $'text/x-shellscript\nJSON text data' "file --mime-type, and of what it is piped"
}

check_man() {
  local p d page none=
  ok "$(man ls | sed 's/.\x08//g' | sed -n '/^NAME/{n;s/^ *//p}')" "ls - list directory contents" "man"
  ok "$(man 5 passwd | head -1 | tr -s ' '; man passwd | head -1 | tr -s ' ')" \
    $'PASSWD(5) File Formats and Configuration PASSWD(5)\nPASSWD(1) User Commands PASSWD(1)' "the section matters"
  ok "$(whatis -s 1 doas mandoc sqlite3)" "$(printf '%s\n' \
    "doas(1) - execute commands as another user" \
    "mandoc(1) - format manual pages" \
    "sqlite3(1) - A command line interface for SQLite version 3")" "whatis"
  ok "$(apropos -s 8 'routing' | grep -c '^ip-route(8) ')" 1 "apropos"
  ok "$(man nosuchpage 2>&1; echo $?)" $'man: No entry for nosuchpage in the manual.\n5' "a page that there is none of"
  # Whose page is there without the program?
  for page in /usr/share/man/man[18]/*; do
    p=${page##*/}; p=${p%.*}
    case $p in
      git-* | gitk | gitweb | ip-* | tc-*) continue ;;
      builtins) p=bash ;;
    esac
    type -P "$p" >/dev/null || none+=" $p"
  done
  ok "$none" "" "pages of programs that are here"
  # One's own pages, which are not in the index.
  mkdir -p my/man1; printf '.Dd today\n.Dt MINE 1\n.Os\n.Sh NAME\n.Nm mine\n.Nd a page\n' >my/man1/mine.1
  ok "$(MANPATH=$PWD/my: man mine 2>/dev/null | grep -c 'a page') $(man ./my/man1/mine.1 | grep -c 'a page')" "1 1" "one's own"
}

check_util_linux() {
  local p first=
  # Two have these: BusyBox is in /bin.
  for p in mount umount kill dmesg hexdump setsid more getopt fdisk losetup; do
    case $(type -P $p) in /usr/*) ;; *) first+=" $p" ;; esac
  done
  ok "$first $(type -P su login newgrp nologin)" $' /usr/bin/su\n/usr/bin/login\n/usr/bin/newgrp\n/usr/sbin/nologin' "found before BusyBox's"
  ok "$(login --version 2>&1 | grep -c util-linux)" 0 "login is shadow's"
  doas mkdir mnt
  ok "$(mount -t tmpfs x mnt 2>&1 | head -1)" "mount: $PWD/mnt: must be superuser to use mount." "mount is for root"
  ok "$(doas mount -t tmpfs -o size=1M x mnt && doas touch mnt/a && mountpoint mnt && findmnt -rno FSTYPE,SOURCE mnt)" \
    "mnt is a mountpoint"$'\n'"tmpfs x" "mount and findmnt"
  doas mkdir bound
  ok "$(doas mount --bind mnt bound && ls bound; doas mount -o remount,ro mnt && doas touch mnt/b 2>&1)" \
    "a"$'\n'"touch: cannot touch 'mnt/b': Read-only file system" "bind, remount"
  ok "$(doas umount bound mnt; ls mnt bound; mountpoint mnt)" $'bound:\n\nmnt:\nmnt is not a mountpoint' "umount"
  # A disk of our own in a file, with a partition.
  if [ -b /dev/loop0 ] || [ -e /dev/loop-control ]; then
    truncate -s 4M disk && echo ',,L' | sfdisk -q disk
    ok "$(sfdisk -d disk | grep -c '^disk1.*type=83')" 1 "sfdisk"
  fi
  ok "$(lsblk -no NAME,MOUNTPOINT /dev/vda | tr -s ' ') $(doas blkid -s TYPE -o value /dev/vda)" "vda /run/sets/base erofs" "lsblk and blkid"
  ok "$(flock lock sh -c 'flock -n lock echo no || echo locked')" locked "flock"
  ok "$(script -qec 'tty | cut -c-8; exit 3' log; echo $?; grep -c /dev/pts log)" $'/dev/pts\r\n3\n1' "script"
  ok "$(getopt -o ab: -l long: -- -b x --long y z)" " -b 'x' --long 'y' -- 'z'" "getopt"
  ok "$(uuidgen | tr -c '\n-' x) $(uuidgen -s -n @dns -N example.org)" "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx aad03681-8b63-5304-89e0-8ca8f49461b5" "uuidgen"
  ok "$(cal 2 2028 | grep -c 29; echo b a | rev; printf 'a b\ncc d\n' | column -t)" $'1\na b\na   b\ncc  d' "cal, rev and column"
  ok "$(doas unshare -m sh -c 'mount -t tmpfs x mnt && mountpoint -q mnt && echo in'; mountpoint -q mnt || echo out)" $'in\nout' "unshare -m"
  ok "$(taskset -p $$ | tail -c 2) $(prlimit -n -o SOFT --noheadings) $(lscpu | grep -c riscv32) $(lslocks -n | wc -l)" "1 1024 1 0" "taskset, prlimit, lscpu, lslocks"
  ok "$(more /etc/passwd | head -1; namei /usr/bin/ls | tail -2 | tr -s ' ')" $'root:x:0:0:root:/root:/usr/bin/bash\n l ls -> coreutils\n - coreutils' "more and namei"
}

check_iproute2() {
  ok "$(ip -br link) $(ip -j link | grep -o '"mtu":[0-9]*')" 'lo               DOWN           00:00:00:00:00:00 <LOOPBACK>  "mtu":65536' "ip link: there is only lo"
  ok "$(doas ip link set lo up && ip -br link | tr -s ' ')" "lo UNKNOWN 00:00:00:00:00:00 <LOOPBACK,UP,LOWER_UP> " "ip link set"
  ok "$(ip link show type dummy) $(ip link set lo down 2>&1)" " RTNETLINK answers: Operation not permitted" "and it is root's to set"
  doas ip link set lo down
  ok "$(genl ctrl list | grep -c '^Name: nlctrl')" 1 "genl"
  ok "$(tc -V; bridge -V; ss -V)" $'tc utility, iproute2-6.19.0\nbridge utility, 6.19.0\nss utility, iproute2-6.19.0' "tc, bridge and ss start"
}

check_curl() {
  local p
  echo hello >file
  ok "$(curl -s "file://$PWD/file")" hello "curl of a file"
  ok "$(curl --version | sed -n 's/^curl \([^ ]*\) .*\(mbedTLS.*\)/\1 \2/p')" "8.18.0 mbedTLS/3.6.5 zlib/1.3.1" "its version"
  ok "$(curl -sS http://127.0.0.1/ 2>&1)" "curl: (7) failed to open socket: Address family not supported by protocol" "there is no network"
  ok "$(curl -sS https://example.org/ 2>&1)" "curl: (6) Could not resolve host: example.org" "nor names in it"
  ok "$(($(grep -c BEGIN /usr/share/ssl/cert.pem) > 100))" 1 "certificates"
  # What answers here is a program of our own on a Unix socket.
  if type cc >/dev/null 2>&1; then
    cat >serve.c <<'END'
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>
int main(void) {
  struct sockaddr_un a = {AF_UNIX, "socket"};
  int s = socket(AF_UNIX, SOCK_STREAM, 0), c;
  char in[1000];
  static const char out[] = "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nhi\n";
  if (bind(s, (void *)&a, sizeof a) || listen(s, 1)) return 1;
  c = accept(s, 0, 0);
  read(c, in, sizeof in);
  write(c, out, sizeof out - 1);
}
END
    cc -o serve serve.c && ./serve & for p in {1..600}; do [ -S socket ] && break; sleep .1; done
    ok "$(ss -xl 2>/dev/null | grep -c " socket ") $(curl -s --unix-socket socket http://here/)" "1 hi" "HTTP over a Unix socket, which ss lists"
    wait
  fi
}

check_sqlite() {
  local db
  for db in /tmp/morecheck.db ~/.morecheck.db "$dir/db"; do
    rm -f "$db"*
    ok "$(sqlite3 "$db" "create table t(a primary key, b); with recursive n(i) as (select 1 union all select i+1 from n where i<1000)
      insert into t select i, 'x' || i from n; select count(*), sum(a), max(b) from t;"; sqlite3 "$db" "pragma integrity_check; select b from t where a=77")" \
      $'1000|500500|x999\nok\nx77' "a database in ${db%/*}"
    if [ "$(stat -f -c %T "${db%/*}")" = v9fs ]; then # in the page, /home is
      sqlite3 "$db" "pragma journal_mode=wal; delete from t;" >/dev/null 2>&1
      ok "$? $(sqlite3 "$db" "pragma locking_mode=exclusive" "pragma journal_mode=delete"; sqlite3 "$db" "select count(*) from t")" \
        $'10 exclusive\ndelete\n1000' "a write-ahead log does not work there, and can be undone"
    else
      ok "$(sqlite3 "$db" "pragma journal_mode=wal; delete from t where a>10;" "select count(*) from t"; sqlite3 "$db" "select count(*) from t")" \
        $'wal\n10\n10' "with a write-ahead log"
    fi
    rm -f "$db"*
  done
  ok "$(sqlite3 :memory: "select json_extract('{\"a\":[1,2]}','\$.a[1]'), round(sqrt(2),4); create virtual table f using fts5(t); insert into f values('one two'),('three'); select * from f('two');")" \
    $'2|1.4142\none two' "json, mathematics, full text"
  # Its shell edits lines with readline, on a terminal.
  # That has to be there before anybody types.
  prompts() { for p in {1..300}; do [ "$(grep -ao 'sqlite> ' typed | wc -l)" -lt "$1" ] || break; sleep .1; done; }
  : >typed
  { prompts 1; printf 'select 6*8;\e[D\x7f7\n'; for p in {1..300}; do ! grep -qa $'\r42\r' typed || break; sleep .1; done; printf '.quit\n'; } |
    TERM=vt100 script -qfec 'sqlite3 :memory:' typed >/dev/null
  ok "$(grep -ac $'\r42\r' typed)" 1 "editing a line"
  if type cc >/dev/null 2>&1; then
    printf '%s\n' '#include <sqlite3.h>' '#include <stdio.h>' 'int main(void) {' \
      'sqlite3 *d; sqlite3_stmt *s; sqlite3_open(":memory:", &d);' \
      'sqlite3_prepare_v2(d, "select 6*7", -1, &s, 0); sqlite3_step(s);' \
      'printf("%s %d\n", sqlite3_libversion(), sqlite3_column_int(s, 0)); }' >prog.c
    ok "$(cc -o prog prog.c -lsqlite3 2>&1 && ./prog)" "3.46.1 42" "a program with the library"
  fi
}

for part in ${*:-file man util_linux iproute2 curl sqlite}; do
  echo "== $part"
  "check_$part"
done
cd / && doas rm -rf "$dir"
echo "morecheck: $failed failed"
[ $failed = 0 ]
