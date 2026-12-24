// Integer-mode benchmark: a sieve, a matrix product and a checksum, so that
// the mix has loads, stores, multiplies, branches and calls.
typedef unsigned u32;
#define POWEROFF (*(volatile u32 *)0x10010000)
#define CONSOLE (*(volatile unsigned char *)0x10000000)

static unsigned char sieve[1 << 16];
static u32 a[48][48], b[48][48], c[48][48];

static __attribute__((noinline)) u32 primes(void) {
  u32 n = 0;
  for (u32 i = 0; i < sizeof sieve; i++) sieve[i] = 1;
  for (u32 i = 2; i < sizeof sieve; i++) {
    if (!sieve[i]) continue;
    n++;
    for (u32 j = i * 2; j < sizeof sieve; j += i) sieve[j] = 0;
  }
  return n;
}
static __attribute__((noinline)) u32 matmul(u32 s) {
  u32 t = 0;
  for (u32 i = 0; i < 48; i++)
    for (u32 j = 0; j < 48; j++) a[i][j] = i * j + s, b[i][j] = i ^ j;
  for (u32 i = 0; i < 48; i++)
    for (u32 j = 0; j < 48; j++) {
      u32 x = 0;
      for (u32 k = 0; k < 48; k++) x += a[i][k] * b[k][j];
      c[i][j] = x;
      t = (t << 5 | t >> 27) ^ x;
    }
  return t;
}
static void put(const char *s) {
  while (*s) CONSOLE = *s++;
}
int main(void) {
  u32 ok = 1, t = 0;
  for (u32 r = 0; r < 60; r++) {
    ok &= primes() == 6542;
    t ^= matmul(r);
  }
  put(ok && t ? "bench done\n" : "bench went wrong\n");
  POWEROFF = !(ok && t);
  for (;;) {}
}
__asm__(".section .text.start,\"ax\"\n.globl _start\n_start: la sp, __stack_top\n call main\n");
