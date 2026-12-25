// A purecap C program (il32pc64) on the bare hart: compiled code, not
// hand-written assembly, checking what the ABI and the compiler rely on.
// Reports through tohost like guest/purecap.S does.
#include <cheri_init_globals.h>
typedef __UINT32_TYPE__ u32;
typedef __UINT64_TYPE__ u64;
#define NOINLINE __attribute__((noinline))

_Static_assert(sizeof(void *) == 8 && _Alignof(void *) == 8, "pointer");
_Static_assert(sizeof(long) == 4 && sizeof(__SIZE_TYPE__) == 4, "long");
_Static_assert(sizeof(__UINTPTR_TYPE__) == 8, "uintptr_t");

// Static programs start with untagged globals and a table to fix them from.
__attribute__((nocaprelocs)) void init_globals(void *all) {
  cheri_init_globals_impl(__start___cap_relocs, __stop___cap_relocs, all, all, all, 0, 0);
}

struct node { struct node *next; u32 v; };
static struct node nodes[16];
static NOINLINE int add(int a, int b) { return a + b; }
static NOINLINE int sub(int a, int b) { return a - b; }
static int (*const ops[2])(int, int) = { add, sub };

static NOINLINE u32 sum(int n, ...) {
  __builtin_va_list ap;
  __builtin_va_start(ap, n);
  u32 s = 0;
  while (n--) {
    s += *__builtin_va_arg(ap, u32 *);
    s += (u32)__builtin_va_arg(ap, u64);
  }
  __builtin_va_end(ap);
  return s;
}
static NOINLINE void copy(void *d, const void *s, u32 n) { __builtin_memmove(d, s, n); }
void *memmove(void *d, const void *s, __SIZE_TYPE__ n) {
  // Whole capabilities, so tags travel.
  void **dp = d; void *const *sp = s;
  for (; n >= 8; n -= 8) *dp++ = *sp++;
  char *dc = (char *)dp; const char *sc = (const char *)sp;
  while (n--) *dc++ = *sc++;
  return d;
}
void *memcpy(void *d, const void *s, __SIZE_TYPE__ n) { return memmove(d, s, n); }

// Returns the cause a load through p raises, or 0.
u32 probe(const volatile char *p);

int main(void) {
  int t = 0;
#define CHECK(c) do { ++t; if (!(c)) return t; } while (0)
  // Globals come out of the GOT with their own bounds.
  CHECK(__builtin_cheri_tag_get(nodes));
  CHECK(__builtin_cheri_length_get(nodes) == sizeof nodes);
  for (int i = 0; i < 16; i++) nodes[i] = (struct node){ &nodes[(i + 1) % 16], i };
  u32 s = 0; struct node *p = nodes;
  do s += p->v; while ((p = p->next) != nodes);
  CHECK(s == 120);
  // Function pointers are sealed entries.
  CHECK(__builtin_cheri_sealed_get(ops[0]));
  CHECK(ops[s & 1](40, 2) == 42 && ops[1](40, 2) == 38);
  // Stack objects are bounded, and varargs carry capabilities and u64s.
  u32 a = 1, b = 2;
  CHECK(__builtin_cheri_length_get(&a) == 4);
  CHECK(sum(2, &a, 10ull, &b, 20ull) == 33);
  // memmove keeps tags.
  struct node n2;
  copy(&n2, &nodes[3], sizeof n2);
  CHECK(__builtin_cheri_tag_get(n2.next) && n2.next->v == 4);
  // Out of bounds, and an integer made into a pointer, both fault.
  char buf[16];
  volatile int i16 = 16;
  buf[15] = 7;
  CHECK(probe(buf + 15) == 0);
  CHECK(probe(buf + i16) == 33);
  CHECK(probe((char *)(__UINTPTR_TYPE__)0x80000000u) == 33);
  // Atomics on capabilities.
  struct node *head = &nodes[0], *want = &nodes[0];
  CHECK(__atomic_compare_exchange_n(&head, &want, &nodes[1], 0, 5, 5));
  CHECK(__builtin_cheri_tag_get(head) && head->v == 1);
  CHECK(__atomic_exchange_n(&head, &nodes[2], 5)->v == 1 && head->v == 2);
  return 0;
}
