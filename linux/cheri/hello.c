// Smallest purecap init: prints what it was started with, then powers off.
#include <stdint.h>
#include <stddef.h>
static intptr_t sys(long n, uintptr_t a, uintptr_t b, uintptr_t c, uintptr_t d, uintptr_t e, uintptr_t f) {
  register uintptr_t a7 __asm__("ca7") = n;
  register uintptr_t a0 __asm__("ca0") = a;
  register uintptr_t a1 __asm__("ca1") = b;
  register uintptr_t a2 __asm__("ca2") = c;
  register uintptr_t a3 __asm__("ca3") = d;
  register uintptr_t a4 __asm__("ca4") = e;
  register uintptr_t a5 __asm__("ca5") = f;
  __asm__ volatile("ecall" : "+C"(a0) : "C"(a7), "C"(a1), "C"(a2), "C"(a3), "C"(a4), "C"(a5) : "memory");
  return a0;
}
static char buf[256]; static int n;
static void ch(char c) { buf[n++] = c; }
static void str(const char *s) { while (*s) ch(*s++); }
static void hex(uint32_t v) { for (int i = 28; i >= 0; i -= 4) ch("0123456789abcdef"[v >> i & 15]); }
static void flush(void) { ch('\n'); sys(64, 1, (uintptr_t)buf, n, 0, 0, 0); n = 0; }
static void cap(const char *what, const void *p) {
  str(what); str(": "); hex(__builtin_cheri_address_get(p)); str(" ["); hex(__builtin_cheri_base_get(p));
  str("+"); hex(__builtin_cheri_length_get(p)); str("] perms "); hex(__builtin_cheri_perms_get(p));
  str(__builtin_cheri_tag_get(p) ? " tag" : " untagged"); flush();
}
#include <cheri_init_globals.h>
struct aux { uintptr_t type, val; };
static __attribute__((noinline)) void run(char **argv, char **envp, struct aux *aux, void *rw, void *rx);
__attribute__((nocaprelocs)) void start_c(int argc, char **argv, char **envp, struct aux *aux) {
  void *rw = 0, *rx = 0;
  for (struct aux *a = aux; a->type; a++) {
    if (a->type == 60) rw = (void *)a->val;
    if (a->type == 61) rx = (void *)a->val;
  }
  cheri_init_globals_impl(__start___cap_relocs, __stop___cap_relocs, rw, rx, rx, 0, 0);
  run(argv, envp, aux, rw, rx);
}
static void run(char **argv, char **envp, struct aux *aux, void *rw, void *rx) {
  str("hello from purecap userspace"); flush();
  cap("argv", argv); cap("argv[0]", argv[0]); cap("envp", envp); cap("auxv", aux);
  cap("exec rw", rw); cap("exec rx", rx); cap("stack", __builtin_frame_address(0));
  cap("pcc", __builtin_cheri_program_counter_get());
  cap("mmap 64K", (void *)sys(222, 0, 65536, 3, 0x22, -1, 0));
  cap("mmap 1M+4K", (void *)sys(222, 0, 0x101000, 3, 0x22, -1, 0));
  str("write past the end: "); hex(sys(64, 1, (uintptr_t)(buf + 250), 16, 0, 0, 0)); flush();
  sys(142, 0xfee1dead, 672274793, 0x4321fedc, 0, 0, 0);
  for (;;) ;
}
__asm__(".globl _start\n_start:\n  lly gp, __global_pointer$\n  lly t0, start_c\n  jr t0\n");
