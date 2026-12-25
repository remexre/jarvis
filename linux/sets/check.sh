#!/usr/bin/bash
# Checks the programs from the disks: runs in the guest, as setcheck. It builds things in
# DIR, or on a tmpfs. With "slow" it also compiles more than a program or two.
failed=0
ok() {
  if [ "$1" = "$2" ]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
sum() { sha256sum "$@" | cut -c1-16; }
dir=${DIR:-/tmp}/setcheck
rm -rf "$dir"; mkdir -p "$dir"; cd "$dir" || exit 1

# bash
fib() { local n=$1; if ((n < 2)); then echo "$n"; else echo $(($(fib $((n - 1))) + $(fib $((n - 2))))); fi; }
ok "$(fib 9)" 34 "bash: functions and 100 subshells"
declare -A m=([one]=1 [two]=2 [three]=3)
ok "${!m[*]}:$((m[one] + m[two] + m[three]))" "$(printf '%s ' "${!m[@]}" | sed 's/ $//'):6" "bash: maps"
[[ foobar =~ ^foo(.*)$ ]]
ok "${BASH_REMATCH[1]} $(printf %s {a..c}{1..2}) ${m[two]/2/x}" "bar a1a2b1b2c1c2 x" "bash: patterns"
ok "$( (trap 'echo caught' TERM; kill -TERM $BASHPID; echo on) | paste -sd' ')" "caught on" "bash: traps"
ok "$(seq 1 40 | while read -r x; do echo $((x * x)); done | paste -sd+ | bc 2>/dev/null || seq 1 40 | awk '{s += $1 * $1} END {print s}')" 22140 "bash: pipes"
ok "$(diff <(echo a) <(echo b) | paste -sd' ') $(echo c | cat /dev/stdin)" "1c1 < a --- > b c" "bash: commands as files"
printf 'eval :\nset -e\neval false\necho no\n' >s; bash s
ok "$? $(bash -c 'f() { eval :; return 3; }; eval f; echo $?; set -e; eval "eval :; false"; echo no')" "1 3" "bash: errors in eval"

# coreutils and the others
seq 1 30000 >n; head -4000 n >m
ok "$(sort -R m | sort -n | sum)" "$(sum m)" "sort: 4000 lines, shuffled and back"
ok "$(numfmt --to=iec 123456789) $(factor 1000003) $(seq 0.1 0.1 0.5 | paste -sd,)" \
  "118M 1000003: 1000003 0.1,0.2,0.3,0.4,0.5" "coreutils: numbers"
ok "$(head -c 100000 /dev/zero | tr '\0' x | split -b 7k - part. && cat part.* | wc -c; ls part.* | wc -l)" \
  $'100000\n14' "coreutils: split and join"
cp -r /usr/bin/coreutils c && cmp c /usr/bin/coreutils && ln c c2 && mv c2 c3
ok "$(stat -c '%h %a' c3) $(ls -l /usr/bin/ls | awk '{print $NF}')" "2 $(stat -c %a /usr/bin/coreutils) coreutils" "coreutils: files"
sed -n '3~7p' n | sed -E 's/([0-9])$/<\1>/' >s
ok "$(sed -n 2p s) $(grep -cE '^(.)\1' s) $(grep -v 1 s | wc -l)" "1<0> 428 1874" "sed and grep"
ok "$(printf 'left  │ right\nleft\n' | grep -cE 'left +│') $(echo 'é É' | sed 's/é/e/;s/É/E/')" "1 e E" "grep and sed: beyond ASCII"
sed 's/^500$/five hundred/; 600d' n >n2
diff -u n n2 >p; cp n n3; patch -s n3 p
ok "$(sum n3) $(diff n n2 | grep -c '^[<>]')" "$(sum n2) 3" "diff and patch"
ok "$(find . -name 'part.*' -size -7000c -printf '%f %s\n' | xargs -n2 echo)" "part.an 6816" "find and xargs"
ok "$(gawk 'BEGIN { x["a"] = 1; printf "%.10f %s %d\n", atan2(0, -1), strftime("%F", 0, 1), length(x) }')" \
  "3.1415926536 1970-01-01 1" "gawk"

if [ -x /usr/bin/cc ]; then
  cat >hello.c <<'C'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
  char *s = malloc(16);
  strcpy(s, argv[1]);
  printf("hello, %s: %zu bytes a pointer, %.3f, %d\n", s, sizeof s, 1.0 / 3, __builtin_cheri_tag_get(s));
  if (argc > 2) s[atoi(argv[2])] = 1;
  puts("still here");
}
C
  cat >Makefile <<'M'
CFLAGS = -O2 -Wall
hello: hello.o twice.o
twice.c:
	echo 'int twice(int x) { return 2 * x; }' >$@
M
  ok "$(make 2>&1 | tail -1)" "cc   hello.o twice.o   -o hello" "make and clang: hello"
  ok "$(./hello there)" $'hello, there: 8 bytes a pointer, 0.333, 1\nstill here' "hello runs"
  ok "$(./hello there 16 2>&1 | tail -1; echo "${PIPESTATUS[0]}")" $'hello, there: 8 bytes a pointer, 0.333, 1\n139' \
    "writing one byte past malloc() stops it"
  cat >t.cc <<'C'
#include <iostream>
#include <map>
#include <stdexcept>
#include <string>
int main() {
  std::map<std::string, int> m{{"b", 2}, {"a", 1}};
  for (auto &[k, v] : m) std::cout << k << v << ' ';
  try { m.at("c"); } catch (const std::out_of_range &) { std::cout << "caught\n"; }
}
C
  ok "$(c++ -O1 -o t t.cc 2>&1 && ./t)" "a1 b2 caught" "clang++: containers and exceptions"
  echo 'int twice(int x) { return 2 * x + y; }' >bad.c
  ok "$(cc -c bad.c 2>&1 | grep -o "error: use of undeclared identifier 'y'")" \
    "error: use of undeclared identifier 'y'" "clang: an error"
  ar rcs libt.a twice.o
  ok "$(nm libt.a | grep -c ' T twice') $(objdump -d twice.o | grep -c ret) $(strip hello && ./hello x | wc -l)" "1 1 2" \
    "ar, nm, objdump, strip"
fi
cd /; rm -rf "$dir"
echo "setcheck: $failed failed"
