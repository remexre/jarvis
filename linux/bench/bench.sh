#!/usr/bin/bash
# What scripts/bench.sh runs in the guest. Everything is timed by the guest's clock, which
# is the host's.
cp "$(dirname "$0")/bench.c" /tmp && cd /tmp || exit 1
t() {
  local a=${EPOCHREALTIME/./} name=$1 out; shift
  out=$("$@" 2>&1 | sha256sum | cut -c1-8)
  printf 'bench %-8s %6d ms  %s\n' "$name" $(((${EPOCHREALTIME/./} - a) / 1000)) "$out"
}
hello() { printf '#include <stdio.h>\nint main() { puts("hello"); }\n' >h.c; cc -O2 h.c -o h && ./h; }
loop() { local i=0; while ((i < 4000)); do ((i++)); done; echo $i; }
spawn() { local i; for i in {1..60}; do /usr/bin/true; done; }
sum() { head -c 3000000 /dev/zero | sha256sum; }
awk() { gawk 'BEGIN { for (i = 0; i < 60000; i++) { s += i % 7; a[i % 100] = s } print s }'; }
text() { seq 1 15000 | sed -E 's/([0-9])$/<\1>/' | grep -c '1<' ; seq 1 15000 | sort -r | tail -1; }
hello >/dev/null; echo; t cc hello; t cc-c++ cc -O2 -c bench.c -o /dev/null
cc -O2 bench.c -o bench
t bash loop; t spawn spawn; t sha256 sum; t awk awk; t text text
./bench
