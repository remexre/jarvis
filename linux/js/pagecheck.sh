#!/bin/sh
# Checks the files and commands of the page around the machine, which has to offer
# what web/pagetest.js does. Runs in the guest, as pagecheck.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
cd /tmp || exit 1
t=x # scratch file
# What the page has noted. Some of it takes a moment, so `heard` waits for that, with a comma
# after each line, and `quiet` a moment for what should not come.
heard() {
  local h= x i=0
  while [ "$h" != "$1" ] && [ $i -lt 200 ]; do
    x=$(tr '\n' , </page/log); [ "$x" = , ] || h=$h$x
    [ "$h" = "$1" ] || usleep 50000
    i=$((i + 1))
  done
  ok "$h" "$1" "$2"
}
quiet() { usleep 200000; ok "$(cat /page/log)" "" "$1"; }
cat /page/log >/dev/null

# Values.
ok "$(cat /page/text)" hello "read a value"
ok "$(cat /page/text | wc -c)" 6 "which is a line"
echo changed >/page/text; ok "$? $(cat /page/text)" "0 changed" "write it"
echo more >>/page/text; ok "$(cat /page/text | tr '\n' ,)" "changed,more," ">> adds to it"
{ echo a; sh -c 'echo b'; echo c; } >/page/text; ok "$(cat /page/text | tr '\n' ,)" "a,b,c," "several writers of one open file"
{ echo a; sh -c 'echo b'; echo c; } >/page/once; heard "once a,b,c," "which set() of a file() gets as one, at the end"
(echo x >/page/refuses) 2>$t; ok "$? $(grep -c 'busy' $t)" "1 1" "a set() that fails"
: >/page/text; ok "$(cat /page/text | wc -c)" 1 "and nothing empties it, to an empty line"
ok "$(cat /page/json)" '{"a":[1,2]}' "an object is JSON"
echo new >/page/slow; ok "$(cat /page/slow)" new "a slow set() is over when the shell goes on"
cat /tmp/none /page/readonly >/page/slow 2>/dev/null; ok "$(cat /page/slow)" 42 "also if the writer has exited"
cat /page/refuses 2>$t; ok "$? $(grep -c 'Permission denied' $t)" "1 1" "a get() that fails"
cat /page/broken 2>$t; ok "$? $(grep -c 'I/O error' $t)" "1 1" "and one with a bug"
(echo x >/page/readonly) 2>/dev/null; ok $? 1 "no writing without set()"
cat /page/writeonly 2>/dev/null; ok $? 1 "no reading without get()"
echo x >/page/writeonly; heard "set x," "set() alone"
(echo x >/page/nothing) 2>/dev/null; ok $? 1 "no new files"
rm /page/text 2>/dev/null; ok $? 1 "no removing them"
chmod 600 /page/text 2>/dev/null; doas chmod 600 /page/text; ok "$? $(stat -c %a /page/text) $(cat /page/text 2>&1 | grep -c denied)" "0 600 1" "chmod, by root"; doas chmod 666 /page/text

# Bytes.
head -c 300000 /dev/urandom >$t; cat $t >/page/exact; cat /page/exact | cmp - $t; ok $? 0 "300,000 bytes, there and back"
ok "$(cat /page/big | wc -c)" 1000000 "a megabyte"
ok "$(dd if=/page/big bs=1000 count=3 2>/dev/null | md5sum)" "$(cat /page/big | head -c 3000 | md5sum)" "in small reads"
head -c 150000 $t >/page/sink; ok "$? $(cat /page/sunk)" "0 150000" "write() gets it as it comes"
cat $t >/page/sink 2>$t.err; ok "$? $(grep -c 'No space' $t.err)" "1 1" "and can refuse"; rm $t.err
sh -c 'exec >/page/once; echo partial; kill -9 $$'; quiet "a process that is killed sets nothing"

# Streams.
ok "$(head -n 3 /page/ticks | tail -n 1)" "tick 2" "a file that goes on"
heard "ticks: ended," "get() ends when it is closed"
n=0; while read a b; do n=$((n + b)); [ $b = 4 ] && break; done </page/ticks; ok $n 10 "read in a loop"
heard "ticks: ended," "until the loop does"
busybox timeout 1 cat /page/never; ok $? 143 "a signal ends a read that waits"
heard "never: aborted," "and the page hears of it"
cat /page/news >$t & a=$!; cat /page/news >$t.2 & b=$!
# They get what is said once they read, so say something until they do.
i=0; while { [ ! -s $t ] || [ ! -s $t.2 ]; } && [ $i -lt 200 ]; do push x; usleep 50000; i=$((i + 1)); done
push one; push two
i=0; until { grep -q two $t && grep -q two $t.2; } || [ $i = 200 ]; do usleep 50000; i=$((i + 1)); done
kill $a $b; wait $a $b
ok "$(cat $t $t.2 | grep -v x | tr '\n' ,)" "one,two,one,two," "a feed with two readers"

# Commands.
ok "$(add 1 2)" 12 "a function of the page, by name, gets strings"
ok "$(cat /page/bin/add)" "#!/bin/page" "its file"
ok "$(echoes 'a b' '' '$x')" '{"args":["a b","","$x"]}' "arguments"
ok "$(numbers 5 | tr '\n' ,)" "0,1,2,3,4," "a generator prints lines"
fail 2>$t; ok "$? $(cat $t)" "1 fail: too much" "one that throws"
later 200; ok $? 0 "one that takes its time"
status 7; ok $? 7 "exit status"
ok "$(cd /proc; PAGETEST=v where)" "/proc v" "directory and environment"
ok "$(echo abc | upper | upper | cat)" ABC "in a pipeline, twice"
head -c 100000 /dev/zero | tr '\0' a | upper >$t; ok "$(wc -c <$t) $(tr -d A <$t | wc -c)" "100000 0" "100,000 bytes through one"
ok "$(for i in 1 2 3; do echo $i; done | while read x; do add $x 0; done | tr '\n' ,)" "10,20,30," "leaves input that it does not ask for"
both 2>&1 >/dev/null | grep -q err; ok $? 0 "standard error is another"
ok "$(big 100000 | wc -c)" 100001 "a large result"
yes | head -n 2 >/dev/null; ok $? 0 "a closed pipe ends it"
/page/bin/yes | head -n 2 >/dev/null; heard "yes: aborted," "and the page hears of it"
forever & a=$!; heard "forever: runs," "a call that does not end"; kill -9 $a; wait $a; ok $? 137 "kill -9 in the middle of it"; heard "forever: aborted," "which the page hears of"
later 300 & later 300 & wait; ok "$(ls -l /page/bin/later | cut -c1-10)" "-r-xr-xr-x" "two at once"
page /page/text 2>/dev/null; ok $? 126 "a file is not a command"

# Every open file has a channel, of which there are 64.
i=0; while [ $i -lt 70 ]; do cat /page/never 2>>$t.err & i=$((i + 1)); done
i=0; while [ "$(grep -c 'temporarily unavailable' $t.err)" -lt 8 ] && [ $i -lt 200 ]; do usleep 50000; i=$((i + 1)); done
usleep 200000; ok "$(grep -c 'temporarily unavailable' $t.err)" 8 "62 files at once beside /bin/pageexec's, and no more"
kill $(jobs -p); wait; ok "$(cat /page/readonly)" 42 "and they come back"
heard "$(yes never: aborted | head -n 62 | tr '\n' ,)" "and the page hears of each"

# What the page takes back.
cat /page/gone 2>$t & a=$!; heard "gone: read," "somebody reads a file"; withdraw gone; wait $a
ok "$? $(grep -c 'No such device' $t) $([ -e /page/gone ]; echo $?)" "1 1 1" "a file goes away under its reader"
expose dir/deep/er yes; ok "$(cat /page/dir/deep/er)" yes "a new one, in new directories"
expose dir/deep/er no; ok "$(cat /page/dir/deep/er)" no "replaced"
cd /page/dir/deep; withdraw dir; cd /tmp; ok "$([ -e /page/dir ]; echo $?)" 1 "a directory goes away"
many 1500; ok "$(ls /page/many | wc -l)" 1500 "1500 at once"; withdraw many
expose text back; ok "$(cat /page/text)" back "a file replaced"

# From JavaScript.
if [ -e /bin/js ]; then
  pagetest.js || failed=$((failed + 1))
  x= i=0; until case $x in *port:*) true ;; *) [ $i = 200 ] ;; esac; do usleep 50000; x="$x $(cat /page/log)"; i=$((i + 1)); done
  ok "$(echo "$x" | grep -o 'port: .*')" "port: process ended" "an object hears when its process ends"
fi

mkdir $t.d; doas mount -t page page $t.d; ok "$(cat $t.d/text)" back "mounted in another place"; doas umount $t.d; rmdir $t.d
rm -f $t $t.err $t.2
echo "pagecheck: $failed failed"
[ $failed = 0 ]
