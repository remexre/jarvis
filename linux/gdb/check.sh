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

forge=/proc/sys/cheri/ptrace_forge_cap
ok "$(cat $forge) $(ptracetest | grep -v '^ok')" "1 ptracetest: 0 failed" "the kernel's part"
doas sh -c "echo 0 >$forge"
ok "$(doas ptracetest | grep -c 'another user') $(doas ptracetest | grep -v '^ok')" "4 ptracetest: 0 failed" "and with the switch off"
doas sh -c "echo 1 >$forge"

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

o=$(run ./list -- "$usr1" 'break sum' run delete 'print *(int *)run(&hits)' 'print sum(push(n, 5, "five"))' 'print sum($2)')
ok "$(line "$o" '$1 = ')$(line "$o" '$2 = ')" '$1 = 1$2 = 47' "call them with an address and a string"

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

# What the data of programs starts out with, where the kernel does it and where not.
if [ -e /run/usr/new/bin/starttest ]; then
  echo "starttest has been changed by an earlier run, so it is not tried again"
else
  t=$(mktemp -d)
  cp "$(command -v starttest)" "$t/"
  fine='0 of * capabilities are wrong'
  ok "$(starttest)" "shared: $fine" "the kernel puts the capabilities into a program's data"
  ok "$(starttest change; starttest)" "shared: $fine"$'\n'"shared: $fine" "nobody sees what another process writes there"
  ok "$("$t/starttest")" "own: $fine" "a program that is not on a disk does it itself"
  # Whoever starts to change a program gets a copy of it, which is another program then.
  was=$(starttest)
  doas sh -c ": >>$(command -v starttest)"
  ok "$was"$'\n'"$(starttest)" "shared: $fine"$'\n'"own: $fine" "and so does one that could have been changed"
fi

# Programs that are written and compiled here, if there is a compiler.
if ! command -v cc >/dev/null; then
  echo "no compiler, so nothing compiled here was tried"
else
  cd "$(mktemp -d)" || exit 1
  cat >hello.c <<'EOF'
#include <stdio.h>
#include <stdlib.h>

static int count(const char *s, char c) {
  int n = 0;
  while (*s)
    if (*s++ == c) n++;
  return n;
}

int main(int argc, char **argv) {
  char *word = malloc(6);
  snprintf(word, 6, "hello");
  printf("%d\n", count(word, 'l'));
  if (argc > 1) word[atoi(argv[1])] = '?';
  free(word);
  return 0;
}
EOF
  cat >shapes.cc <<'EOF'
#include <stdexcept>
#include <string>
#include <vector>

struct Shape {
  std::string name;
  virtual ~Shape() = default;
  virtual int area() const = 0;
};
struct Square : Shape {
  int side;
  explicit Square(int s) : side(s) { name = "square"; }
  int area() const override {
    if (side < 0) throw std::range_error("side");
    return side * side;
  }
};

template <typename T> T twice(T x) { return x + x; }

int main() {
  std::vector<Square> all{Square(3), Square(4), Square(-1)};
  int sum = 0;
  try {
    for (std::size_t i = 0; i < all.size(); i++) sum += twice(all.data()[i].area());
  } catch (const std::exception &e) {
    return sum;
  }
  return 1;
}
EOF
  cat >calls.cc <<'EOF'
struct Small { int a, b; };
struct Big { int a, b, c, d; };
struct Name { const char *s; };
struct Pair { const char *s; int *p; };

int n = 7;
int size(const char *s) { int i = 0; while (s[i]) i++; return i; }
int small(Small s) { return s.a * 10 + s.b; }
int big(Big s) { return s.a * 1000 + s.b * 100 + s.c * 10 + s.d; }
int name(Name x) { return size(x.s); }
int pair(Pair x) { return size(x.s) + *x.p; }
int ref(int &x) { return x + 1; }
int bigref(const Big &x) { return x.d; }
int many(int a, int b, int c, int d, int e, int f, int g, int h, int i, const char *s, Pair p) {
  return a + b + c + d + e + f + g + h + i + size(s) + pair(p);
}
int apply(int (*f)(const char *), const char *s) { return f(s); }
Big makebig(int x) { return {x, 2, 3, 4}; }
Name makename(const char *s) { return {s}; }
Pair makepair(const char *s, int *p) { return {s, p}; }

int main() {
  int l = 5;
  char text[] = "local";
  Small s{4, 2};
  Big b{1, 2, 3, 4};
  Name x{text};
  Pair p{text, &l};
  const char *lost = (const char *)4242;
  return small(s) + big(b) + name(x) + pair(p) + ref(l) + bigref(b) + size(lost ? "" : lost) +
         many(1, 2, 3, 4, 5, 6, 7, 8, 9, text, p) + apply(size, text) + makebig(1).a +
         size(makename(text).s) + *makepair(text, &n).p;
}
EOF
  ok "$(for f in hello.c shapes.cc calls.cc; do
    if [ $f = hello.c ]; then cc -g -o hello $f; else c++ -g -o ${f%.cc} $f; fi 2>&1
  done)" "" "compile C and C++ here"
  o=$(run ./hello -- 'break count' run bt 'print s' 'info source' next next step 'print n' finish next)
  ok "$(line "$o" 'Breakpoint 1, ')" "Breakpoint 1, count (s=0x* \[V:*:C:rw.C.l*:0x*-0x*\] \"hello\", c=108 'l') at hello.c:5" "C: break and run"
  ok "$(line "$o" '#1 ')" '#1  0x* in main (argc=1, argv=0x*) at hello.c:14' "C: backtrace"
  ok "$(grep -c '^5	  int n = 0;$' <<<"$o")" 1 "C: the source"
  ok "$(line "$o" 'Value returned is')" 'Value returned is * = 2' "C: finish"
  o=$(run ./hello 6 -- run bt 'print word' 'info locals')
  ok "$(line "$o" '#0 ')" '#0  *main (argc=2, argv=0x*) at hello.c:15' "C: a write out of bounds"
  ok "$(line "$o" '$1 = ')" '$1 = 0x* \[V:*\] "hello"' "C: the pointer that it went by"

  o=$(run ./shapes -- 'break Square::area' run bt 'print side' 'print *this' up delete 'print sum' 'print all.size()' \
    'print all.data()[1].area()' 'break twice<int>' continue 'print x' delete 'catch throw' continue bt delete continue)
  ok "$(line "$o" 'Breakpoint 1, ')" 'Breakpoint 1, Square::area (this=0x* \[V:*\]) at shapes.cc:14' "C++: break on a method"
  ok "$(line "$o" '$1 = ')$(line "$o" '$2 = ')" '$1 = 3$2 = {<Shape> = *"square*side = 3*' "C++: members"
  ok "$(line "$o" '$4 = ')$(line "$o" '$5 = ')" '$4 = 3$5 = 16' "C++: call the library's functions and its own"
  ok "$(line "$o" 'Breakpoint 2, ')" 'Breakpoint 2, twice<int> (x=9) at shapes.cc:19' "C++: a template"
  ok "$(line "$o" 'exception thrown')" 'Catchpoint 3 (exception thrown)*' "C++: catch throw"
  ok "$(line "$o" ' in Square::area ')" '#*Square::area (this=0x*) at shapes.cc:14' "C++: backtrace out of a throw"
  ok "$(line "$o" 'exited with code')" '*exited with code 062*' "C++: and it goes on"

  calls=('size(text)' 'size(&text[2])' 'size(text + 1)' 'small(s)' 'big(b)' 'name(x)' 'pair(p)'
    'ref(l)' 'ref(n)' 'bigref(b)' 'many(1,2,3,4,5,6,7,8,9,text,p)' 'apply(size, text)' 'makebig(9)' 'big(makebig(9))'
    'name(makename(text))' 'pair(makepair(text, &n))' 'makepair(text, &n)')
  want='5 3 4 42 1234 5 10 6 8 4 60 5 {a = 9, b = 2, c = 3, d = 4} 9234 5 12 {s = 0x* \[V:*\] "local", p = 0x* \[V:*\]} '
  o=$(run ./calls -- 'break small' run up delete "${calls[@]/#/print }")
  ok "$(sed -n 's/^\$[0-9]* = //p' <<<"$o" | tr '\n' ' ')" "$want" "call functions with all kinds of arguments"
  o=$(run ./calls -- 'break small' run up delete 'print size(lost)')
  ok "$(line "$o" SIGSEGV)" '*SIGSEGV*' "but not with a pointer that the program lost"
fi

echo "gdbcheck: $failed failed"
