#!/bin/sh
# Checks a mount: runs in the guest, as filecheck.
#   filecheck          the host's directories: an empty one on /mnt and one with a file
#                      "hello" on /ro, with scripts/check-files.sh on the other side
#   filecheck DIR      as root: files that the browser keeps, or anything that is a whole Linux
#                      file system
#   filecheck DIR again    what that has left, after a restart
# SEEDS is how many random runs of each kind.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
seeds=${SEEDS:-10}
host=; [ $# = 0 ] && host=1
cd "${1:-/mnt}" || exit 1
state() {
  find . | grep -vxE '.|./state|./[.].*' | sort >/tmp/all # nor what shells leave
  xargs stat -c '%n %a %u %g %h %Y %F %t %T' </tmp/all
  find . -type f | grep -vxE './state|./[.].*' | sort | xargs sha256sum
  find . -type l | sort | xargs -n 1 readlink
}
if [ "$2" = again ]; then
  state >/tmp/state
  [ -s state ]; ok "$? $(cmp state /tmp/state 2>&1 | head -1)" "0 " "everything is as it was"
  echo "filecheck: $failed failed"
  exit $failed
fi

# The same random calls here and on a tmpfs. They differ only in what lseek() makes of
# holes and of directories, and in what follows from that, so runs with either are out.
seed=1 same=0
while [ $same -lt $seeds ]; do
  mkdir -p a /tmp/a
  (cd /tmp/a && replay $seed 400) >/tmp/want
  (cd a && replay $seed 400) >/tmp/got
  if cmp -s /tmp/want /tmp/got; then same=$((same + 1))
  else
    first=$(diff -U0 /tmp/want /tmp/got | sed -n 's/^-[0-9]* //p' | head -1)
    case $first in
      "12: lseek "*" "[23]" = "*) ;;
      *) echo "FAIL seed $seed differs from tmpfs: $first"; failed=$((failed + 1)) same=$((same + 1)) ;;
    esac
  fi
  rm -rf a /tmp/a; seed=$((seed + 1))
done
echo "ok   $seeds runs of 400 random system calls, as on a tmpfs"
seed=1
while [ $seed -le $seeds ]; do
  filetest $seed 400 t || failed=$((failed + 1))
  seed=$((seed + 1))
done

# Programs, links, modes and times.
cp /bin/busybox /bin/filetest .; ok "$(sha256sum <busybox)" "$(sha256sum </bin/busybox)" "a program, copied"
./filetest 1 10 t >/dev/null; ok $? 0 "and run from here"
ln -s hello s; ln busybox h; ok "$(readlink s) $(stat -c %h busybox)" "hello 2" "links"
chmod 640 t; ok "$(stat -c '%a %u %g' t)" "640 $(id -u) $(id -g)" "modes, and we own what we make"
if [ $host ]; then
  doas chown 0:0 t; ok "$? $(stat -c %u t)" "0 1000" "chown to root changes nothing"
  doas chown 1:1 t 2>/dev/null; ok $? 1 "and to somebody else fails"
  doas cp t t2; ok "$(stat -c '%u %g' t2)" "1000 1000" "what root makes is ours too"; rm t2
else
  chown 0:0 t; ok $? 0 "chown to root"
  chown 12:345678 h; ok "$(stat -c '%u %g' busybox)" "12 345678" "or to anybody"
  mknod null c 1 3; echo x >null; ok "$? $(cat null)" "0 " "a device"
  cp /bin/busybox suid; chmod 4755 suid; ok "$(stat -c %a suid)" 4755 "set-user-id"
fi
cp -p /init i; ok "$(stat -c %Y i)" "$(stat -c %Y /init)" "times"
mkfifo p; (echo through >p &); ok "$(cat p)" through "a pipe"
mkdir -p d/e; touch d/e/f; mv d g; ok "$(find g | sort | tr '\n' ' ')" "g g/e g/e/f " "directories"
rmdir g 2>/dev/null; ok $? 1 "a full one stays"
exec 3<>u; echo kept >&3; rm u; ok "$(cat /proc/self/fd/3; ls u 2>/dev/null)" kept "an open file outlives its name"
exec 3>&-
i=0; while [ $i -lt 500 ]; do : >"g/$i"; i=$((i + 1)); done; ok "$(ls g | wc -l)" 501 "a directory of 501"

if [ $host ]; then
# Read-only.
ok "$(cat /ro/hello)" "hello from the host" "reading what is read-only"
for c in 'echo x >/ro/hello' 'echo x >>/ro/new' 'rm /ro/hello' 'mkdir /ro/d' 'chmod 777 /ro/hello' 'mv /ro/hello /ro/x' 'ln -s a /ro/b'; do
  sh -c "$c" </dev/null 2>/dev/null && { echo "FAIL it let us: $c"; failed=$((failed + 1)); }
done
# The host is who refuses, and not only our own mount options.
doas mount -o remount,rw /ro; sh -c 'echo x >/ro/hello' 2>/dev/null; ok "$? $(cat /ro/hello)" "1 hello from the host" "even when remounted"

# Files that the host changes, while they are open here and after.
printf 'one\n' >log; echo old >f; seq 1 3000 >big
exec 3<log 4<big 5<f; cat <&3 >/dev/null; head -c 100 <&4 >/dev/null
echo >ready; while [ ! -e go ]; do usleep 20000; done
ok "$(cat f)" "newer" "a file the host has written"
ok "$(cat <&5)" "newer" "even by an old descriptor"
ok "$(tail -n 1 big) $(cat log | tr '\n' ' ')" "6000 one two " "and longer ones"
echo three >>log; ok "$(cat log | tr '\n' ' ')" "one two three " "appending to what the host appended to"
ok "$(cat "from host")" hi "a new file"
exec 3<&- 4<&- 5<&-
rm -f go ready
fi
echo "last words" >last
rm p; mkfifo p # a pipe that was used has times that only the guest knows
[ $host ] || state >state
echo "filecheck: $failed failed"
[ $failed = 0 ]
