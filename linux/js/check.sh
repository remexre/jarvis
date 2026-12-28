#!/bin/sh
# Checks JavaScript processes against ordinary ones. Runs in the guest, as jscheck.
# SEEDS is how many runs of random system calls to compare, and FIRST the first.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
cd /tmp || exit 1

jstest.js </dev/null || failed=$((failed + 1))

# How a shell sees them.
js -e 'sys.exit(3)'; ok $? 3 "exit status"
js -e ''; ok $? 0 "running off the end is status 0"
ok "$(js -e 'throw new Error("oops")' 2>&1 | grep -c oops)" 1 "an uncaught error goes to standard error"
js -e 'throw 1' 2>/dev/null; ok $? 1 "and is status 1"
js -e 'syntax error' 2>/dev/null; ok $? 1 "so is a syntax error"
js /no/such 2>/dev/null; ok $? 1 "and a missing program"
js -e 'await new Promise((f) => setTimeout(f, 50)); sys.exit(5)'; ok $? 5 "await at the top level"
js -e 'setTimeout(() => { throw 1 }, 1); await new Promise(() => {})' 2>/dev/null; ok $? 1 "an error in a callback"
js -e 'sys.kill(sys.getpid(), "SIGTERM")'; ok $? 143 "death by signal"
js -e 'for (;;) sys.write(1, "y\n")' | head -2 >/dev/null; ok $? 0 "a closed pipe ends it, by SIGPIPE"
js -e 'for (;;);' & pid=$!; usleep 300000; kill -9 $pid; wait $pid; ok $? 137 "kill -9 of an endless loop"
busybox timeout 1 js -e 'sys.sleep(100)'; ok $? 143 "timeout"
js -e 'sys.exec("echo", ["echo", "execed"])' >x; ok "$(cat x)" execed "exec() of an ordinary program"
ok "$(js -e 'sys.exec("js", ["js", "-e", "console.log(sys.getpid() === Number(sys.argv[1]))", String(sys.getpid())])')" true "and of another, with the same pid"
ok "$(echo a b c | js -e 'sys.writeAll(1, sys.readAll(0))' | wc.js | wc -c)" 30 "pipelines"
ok "$(js -e 'console.log(sys.argv.length)' 'x y' z)" 3 "js -e with arguments"
js -e 'sys.kill(sys.getpid(), "SIGSTOP"); sys.exit(6)' & pid=$!
i=0; until s=$(sed -n 's/^State:.\(.\).*/\1/p' /proc/$pid/status); [ "$s" = T ] || [ $i = 200 ]; do usleep 50000; i=$((i + 1)); done; ok "$s" T "SIGSTOP stops it"
kill -CONT $pid; wait $pid; ok $? 6 "and SIGCONT continues"

# The same work, done both ways.
# What is here: the start of each file is enough, since some are 10 GB of holes.
tree() {
  find . | sort | while read f; do
    stat -c '%A %n' "$f"
    if [ -f "$f" ]; then stat -c %s "$f"; head -c 200000 "$f" | md5sum; fi
  done | md5sum
}
i=0; while [ $i -lt 3000 ]; do echo "line $i of  some text"; i=$((i + 1)); done >text
busybox wc text >want; wc.js text >got; ok "$(cat got)" "$(cat want)" "wc of a file"
wc.js <text >got; busybox wc <text >want; ok "$(cat got)" "$(cat want)" "wc of standard input"
first=${FIRST:-1} last=$((${FIRST:-1} + ${SEEDS:-20} - 1))
seed=$first
while [ $seed -le $last ]; do
  mkdir ra rb
  (cd ra && replay $seed 400) >want
  (cd rb && replay.js $seed 400) >got
  if ! cmp got want || [ $(wc -l <got) != 400 ]; then
    echo "FAIL seed $seed"
    diff want got | head -20
    failed=$((failed + 1))
  fi
  a=$(cd ra && tree) b=$(cd rb && tree)
  [ "$a" = "$b" ] || { echo "FAIL seed $seed leaves other files"; failed=$((failed + 1)); }
  rm -rf ra rb
  seed=$((seed + 1))
done
echo "ok   $((seed - first)) runs of 400 random system calls, compared"
rm -f got want text x
echo "jscheck: $failed failed"
[ $failed = 0 ]
