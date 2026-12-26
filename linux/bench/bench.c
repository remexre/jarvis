// Loops of one kind each, for scripts/bench.sh. Each prints how many ms it took and a
// value that does not depend on the machine.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

static uint32_t rnd;
static uint32_t next(void) { return rnd = rnd * 1103515245 + 12345, rnd >> 8; }

static uint32_t mix(void) {
  static volatile uint32_t t[64];
  uint32_t h = 1;
  for (uint32_t i = 0; i < 20000000; i++) h = h * 31 ^ (t[i & 63] + i);
  return h;
}
static uint32_t sieve(void) {
  enum { N = 2000000 };
  char *c = calloc(N, 1);
  uint32_t n = 0;
  for (int r = 0; r < 4; r++) {
    memset(c, 0, N);
    for (uint32_t i = 2; i < N; i++) {
      if (c[i]) continue;
      n++;
      for (uint32_t j = 2 * i; j < N; j += i) c[j] = 1;
    }
  }
  free(c);
  return n;
}
struct node { struct node *l, *r; uint32_t key; };
static struct node *insert(struct node *n, struct node *new) {
  if (!n) return new;
  if (new->key < n->key) n->l = insert(n->l, new);
  else n->r = insert(n->r, new);
  return n;
}
static uint32_t sum(struct node *n, uint32_t d) { return n ? n->key * d + sum(n->l, d + 1) + sum(n->r, d + 1) : 0; }
static uint32_t tree(void) {
  enum { N = 30000 };
  struct node *all = calloc(N, sizeof *all), *root = 0;
  rnd = 1;
  for (int i = 0; i < N; i++) all[i].key = next(), root = insert(root, &all[i]);
  uint32_t s = 0;
  for (int i = 0; i < 50; i++) s = s * 3 + sum(root, i);
  free(all);
  return s;
}
static int less(const void *a, const void *b) {
  return strcmp(*(char *const *)a, *(char *const *)b);
}
static uint32_t sort(void) {
  enum { N = 40000 };
  static char text[N][12];
  static char *at[N];
  rnd = 2;
  for (int i = 0; i < N; i++) snprintf(at[i] = text[i], 12, "%u", next());
  qsort(at, N, sizeof *at, less);
  uint32_t h = 0;
  for (int i = 0; i < N; i++) h = h * 31 + at[i][0] + at[i][3];
  return h;
}
static uint32_t heap(void) {
  enum { N = 512 };
  static char *p[N];
  uint32_t s = 0;
  rnd = 3;
  for (int i = 0; i < 200000; i++) {
    uint32_t r = next();
    char **q = &p[r % N];
    free(*q);
    *q = malloc(8 + (r >> 9) % 200);
    **q = r;
    s += **q;
  }
  return s;
}
static uint32_t copy(void) {
  enum { N = 1 << 20 };
  char *a = malloc(N), *b = malloc(N);
  for (int i = 0; i < N; i++) a[i] = i * 7;
  for (int i = 0; i < 150; i++) memcpy(b, a, N), a[i] ^= b[N - 1 - i];
  uint32_t s = 0;
  for (int i = 0; i < N; i++) s = s * 3 + a[i];
  free(a), free(b);
  return s;
}
static uint32_t matrix(void) {
  enum { N = 80 };
  static double a[N][N], b[N][N], c[N][N];
  for (int i = 0; i < N; i++) for (int j = 0; j < N; j++) a[i][j] = i + j, b[i][j] = i - j;
  for (int i = 0; i < N; i++) for (int j = 0; j < N; j++) {
    double s = 0;
    for (int k = 0; k < N; k++) s += a[i][k] * b[k][j];
    c[i][j] = s;
  }
  return (uint32_t)(int64_t)(c[3][5] + c[N - 1][N - 2]);
}

static void run(const char *name, uint32_t (*f)(void)) {
  struct timespec a, b;
  clock_gettime(CLOCK_MONOTONIC, &a);
  uint32_t v = f();
  clock_gettime(CLOCK_MONOTONIC, &b);
  printf("bench %-8s %6ld ms  %08x\n", name, (long)((b.tv_sec - a.tv_sec) * 1000 + (b.tv_nsec - a.tv_nsec) / 1000000), v);
  fflush(stdout);
}
int main(void) {
  run("mix", mix), run("sieve", sieve), run("tree", tree), run("sort", sort);
  run("heap", heap), run("copy", copy), run("matrix", matrix);
}
