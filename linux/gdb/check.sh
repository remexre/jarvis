#!/usr/bin/bash
# Checks gdb and what the kernel does for it: runs in the guest, from the gdb disk, as
# gdbcheck. It debugs the example next to it.
failed=0
dir=${DIR:-/usr/share/gdb/example}
ok() {
  if [[ $1 == $2 ]]; then echo "ok   $3"
  else echo "FAIL $3: got '$1', want '$2'"; failed=$((failed + 1)); fi
}
# run PROGRAM [ARG]... -- COMMAND...: gdb's output for the commands, one after the other
run() {
  local args=() cmd=()
  while [ "$1" != -- ]; do args+=("$1"); shift; done
  shift
  for c; do cmd+=(-ex "$c"); done
  gdb -q -nx -batch -iex 'set width 0' -iex 'set style enabled off' "${cmd[@]}" --args "${args[@]}" 2>&1
}
# The last line that has $2.
line() { grep -F -- "$2" <<<"$1" | tail -1; }

usr1='handle SIGUSR1 nostop noprint pass'   # the example sends itself one

ptracetest | grep -v '^ok' >/tmp/ptracetest
ok "$(cat /tmp/ptracetest)" "ptracetest: 0 failed" "the kernel's part"

cd "$dir" || exit 1
o=$(run ./list -- 'break sum' run bt 'print *n' 'print n->next->name' 'print sizeof(n)' 'info registers csp' \
  'info registers pcc' step step finish)
ok "$(line "$o" 'Breakpoint 1, ')" 'Breakpoint 1, sum (n=0x*) at list.c:2?' "break and run"
ok "$(line "$o" '#1 ')" '#1  0x* in main (argc=1, argv=0x*) at list.c:*' "backtrace"
ok "$(line "$o" '$1 = ')" '$1 = {value = 39, next = 0x* \[V:*:C:rw.C.l*:0x*-0x*\], name = "many\\000*' "a struct, with its pointer as a capability"
ok "$(line "$o" '$2 = ')" '$2 = "two\\000*' "through pointers"
ok "$(line "$o" '$3 = ')" '$3 = 8' "a pointer has 8 bytes"
ok "$(line "$o" 'csp ')" 'csp *0x* \[V:*:C:rw.C.l*' "a capability register"
ok "$(line "$o" 'pcc ')" 'pcc *0x* \[V:*:r.xC*' "pcc"
ok "$(line "$o" 'Value returned is')" 'Value returned is * = 42' "step and finish"

o=$(run ./list -- "$usr1" 'break run' run 'info threads' bt 'thread 1' bt 'delete' continue)
ok "$(line "$o" 'hits 11')" 'hits 11' "a thread"
ok "$(grep -c '^[* ] *[12] *\(Thread\|LWP\)' <<<"$o")" 2 "both threads are listed"
o=$(run ./list -- "$usr1" 'break on_signal' run bt 'delete' continue)
ok "$(grep -c '<signal handler called>' <<<"$o") $(line "$o" ' main ' | sed 's/.* main /main /')" '1 main (argc=1, *' "backtrace out of a signal handler"

o=$(run ./list 8 -- "$usr1" run bt 'info registers pcc' 'print list->name' 'print &list->name[7]')
ok "$(line "$o" 'received signal')" '*received signal SIGSEGV*' "a write out of bounds stops it"
ok "$(line "$o" '#0 ')" '#0  *main (argc=2, argv=0x*) at list.c:*' "where"

o=$(run ./list -- "$usr1" 'break sum' run delete 'print sum(n->next)' 'print sum(n)' 'set var n->value = 40' \
  'set var n->next = n->next->next' 'print sum(n)' continue)
ok "$(line "$o" '$1 = ')$(line "$o" '$2 = ')" '$1 = 3$2 = 42' "call functions with capabilities"
ok "$(line "$o" '$3 = ')" '$3 = 41' "write memory, pointers too"
ok "$(line "$o" 'sum 4')$(line "$o" 'exited normally')" 'sum 41*exited normally*' "and go on"

o=$(run ./list -- 'break sum' run delete 'info registers' 'print sum(n)' 'info registers')
ok "$(grep -c '^c[a-z0-9]* .*\[V:' <<<"$o") $(grep '^[a-z]*[0-9]* .*0x' <<<"$o" | grep -v '#' | sort | uniq -u)" '?? ' "a call puts all registers back"

o=$(run ./list -- "$usr1" 'break on_signal' run 'watch hits' 'delete 1' continue continue)
ok "$(grep -c '^New value = ' <<<"$o")" 2 "watch a variable"
o=$(run ./list -- starti 'stepi 20' 'info registers pcc')
ok "$(line "$o" 'pcc ')" 'pcc *0x* \[V:*' "step from the first instruction"
o=$(run ./list -- 'break puts' 'break printf' run bt 'x/3i $pc' 'disassemble /r sum')
ok "$(line "$o" ' main (')" '#1  0x* in main (*' "backtrace out of a library function"

long=$(printf '1a%.0s' {1..200})
ok "$(gdb -batch -ex "demangle -l c++ _ZN${long}1fEv" 2>&1)" 'a::a::*::a::f()' "a long C++ name"

./list & pid=$!   # it ends at once; attach to one that waits
wait $pid
sleep 100 & pid=$!
o=$(gdb -q -nx -batch -p $pid -ex bt -ex 'info registers csp' -ex detach 2>&1)
ok "$(line "$o" 'csp ')" 'csp *0x* \[V:*' "attach"
ok "$(kill -0 $pid && echo alive)" alive "detach"
kill $pid
echo "gdbcheck: $failed failed"
