#!/usr/bin/bash
# What the guest's clang is trained on: scripts/build-pgo.sh. Runs in the guest, off a disk with
# this directory and some of musl's sources. One argument says which part.
d=$(dirname "$0"); mkdir /tmp/t; cd /tmp/t || exit 1
hello() { printf '#include <stdio.h>\nint main() { puts("hello"); }\n'; }
m() { cc "$@" -std=c99 -D_XOPEN_SOURCE=700 -I"$d"/musl/{arch/riscv32,arch/generic,src/include,src/internal,include} -w; }
set -x
case $1 in
  # The first four are for what every use has in common, see build-pgo.sh.
  start) cc --version ;;
  compile) echo 'int f(int x) { return x; }' >e.c; cc -O2 -c e.c ;;
  link) printf '.globl main\nmain: li a0, 0\n ret\n' >e.s; cc -c e.s; cc e.o -o e && ./e ;;
  hello) hello >h.c; cc h.c -o h && ./h ;;
  c)
    hello >h.c; cc -O2 -Wall -Wextra -g h.c -o h
    cc -O2 -c "$d/game.c"; cc -O1 game.o -lm -lpthread -o game && ./game -n 9 | tail -1
    cc -O0 -g -Wall -c "$d/game.c"; cc -Os -S "$d/game.c" -o - | wc -l
    printf 'int main() { retrun 0 }\nint f(int x) { return y + "a" * x; }\n' >bad.c; cc -Wall -c bad.c ;;
  musl) m -O2 -c "$d"/musl/src/regex/regcomp.c ;;
  musl1) m -O2 -c "$d"/musl/src/{network/inet_pton,math/lgamma_r,stdlib/strtod}.c; m -Os -c "$d/musl/src/regex/regexec.c" ;;
  musl0) m -O2 -c "$d"/musl/src/{stdio/vfscanf,time/__tz,crypt/crypt_sha512}.c; m -O1 -c "$d/musl/src/math/fmal.c"; m -O0 -c "$d"/musl/src/{crypt/crypt_md5,misc/wordexp}.c ;;
  cc) c++ -O2 "$d/shapes.cc" -o s && ./s ;;
  tools)
    # Many small files, as make runs them.
    for i in {1..8}; do printf '#include "all.h"\nint f%d(struct s *p, int n) { for (int i = 0; i < n; i++) p[i].v += strlen(p[i].name) * %d; return printf("%%d\\n", p->v); }\n' $i $i >f$i.c; done
    printf '#include <stdio.h>\n#include <stdlib.h>\n#include <string.h>\nstruct s { const char *name; int v; };\n' >all.h
    printf 'int f1(void *, int);\nint main() { struct { const char *n; int v; } a = {"ab", 1}; return f1(&a, 1) != 2; }\n' >main.c
    printf 'CFLAGS = -O2 -g -MMD\nO = $(patsubst %%.c,%%.o,$(wildcard f*.c))\nprog: main.o lib.a\n\t$(CC) $^ -o $@\nlib.a: $O\n\t$(AR) rcs $@ $^\n' >Makefile
    make && ./prog; nm lib.a | wc -l; ranlib lib.a; ar t lib.a
    cc -c "$d/start.s"; objdump -d start.o main.o | wc -l; objdump -h prog | tail -3; readelf -a main.o | wc -l
    size prog; strip prog; strings prog | wc -l; objcopy -O binary -j .text main.o main.bin; cc -E "$d/game.c" | wc -l; cc --version ;;
esac
set +x; echo "trained on $1"
