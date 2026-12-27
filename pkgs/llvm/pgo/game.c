/* C as small programs have it: structs, tables, state machines, fixed and floating point. */
#include <ctype.h>
#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

#define COUNT(a) (sizeof(a) / sizeof *(a))
#define W 64
#define H 32
enum tile { FLOOR, WALL, DOOR, WATER, STAIRS };
struct pos { int16_t x, y; };
struct thing {
  struct thing *next;
  const struct kind *kind;
  struct pos at;
  int hp;
  unsigned seen : 1, asleep : 1, speed : 6;
};
struct kind {
  const char *name;
  char glyph;
  int hp, attack;
  void (*turn)(struct thing *);
};
static uint8_t map[H][W];
static struct thing *things;
static uint64_t seed = 0x9e3779b97f4a7c15u;
static _Atomic unsigned events;
static char *log_lines[8];

static uint32_t rnd(uint32_t n) {
  seed ^= seed << 13;
  seed ^= seed >> 7;
  seed ^= seed << 17;
  return (uint32_t)((seed >> 32) * (uint64_t)n >> 32);
}
__attribute__((format(printf, 1, 2))) static void say(const char *f, ...) {
  char *s = NULL;
  va_list ap;
  va_start(ap, f);
  if (vasprintf(&s, f, ap) < 0) exit(1);
  va_end(ap);
  unsigned i = atomic_fetch_add(&events, 1) % COUNT(log_lines);
  free(log_lines[i]);
  log_lines[i] = s;
}
static bool open_at(struct pos p) {
  if (p.x < 0 || p.y < 0 || p.x >= W || p.y >= H) return false;
  switch (map[p.y][p.x]) {
  case WALL: case WATER: return false;
  default: return true;
  }
}
static struct thing *at(struct pos p) {
  for (struct thing *t = things; t; t = t->next)
    if (!memcmp(&t->at, &p, sizeof p)) return t;
  return NULL;
}
static void wander(struct thing *t) {
  static const struct pos step[] = {{1, 0}, {-1, 0}, {0, 1}, {0, -1}};
  struct pos p = step[rnd(COUNT(step))];
  p.x += t->at.x, p.y += t->at.y;
  struct thing *o = at(p);
  if (o && o != t) {
    o->hp -= t->kind->attack + rnd(3);
    say("%s hits %s (%d left)", t->kind->name, o->kind->name, o->hp);
  } else if (open_at(p)) {
    t->at = p;
  }
}
static void sleeper(struct thing *t) {
  if (t->asleep && rnd(10)) return;
  t->asleep = 0;
  wander(t);
}
static const struct kind kinds[] = {
  {"rat", 'r', 4, 1, wander}, {"ogre", 'O', 30, 6, sleeper}, {.name = "snake", .glyph = 's', .hp = 9, .attack = 3, .turn = wander},
};
static void room(int x, int y, int w, int h) {
  for (int j = y; j < y + h && j < H; j++)
    for (int i = x; i < x + w && i < W; i++)
      map[j][i] = j == y || j == y + h - 1 || i == x || i == x + w - 1 ? WALL : FLOOR;
}
static void light(struct pos from, float radius, float out[H][W]) {
  for (int j = 0; j < H; j++)
    for (int i = 0; i < W; i++) {
      float dx = i - from.x, dy = j - from.y, d = sqrtf(dx * dx + dy * dy);
      out[j][i] = d < radius ? 1.0f - d / radius : 0.0f;
    }
}
static int by_hp(const void *a, const void *b) {
  const struct thing *const *x = a, *const *y = b;
  return ((*x)->hp > (*y)->hp) - ((*x)->hp < (*y)->hp);
}
static void *count(void *arg) {
  long *n = arg;
  for (int i = 0; i < 1000; i++) {
    *n += i & 1 ? i : -i / 3;
    atomic_fetch_add_explicit(&events, 1, memory_order_relaxed);
  }
  return NULL;
}
static long number(const char *s, char **end) {
  long v = 0;
  int sign = *s == '-' ? s++, -1 : 1;
  if (!isdigit((unsigned char)*s)) { errno = EINVAL; goto out; }
  do v = v * 10 + (*s - '0'); while (isdigit((unsigned char)*++s));
out:
  if (end) *end = (char *)s;
  return v * sign;
}
int main(int argc, char **argv) {
  static float bright[H][W];
  long turns = 50, sums[4] = {0};
  for (int c; (c = getopt(argc, argv, "n:s:h")) != -1;) switch (c) {
    case 'n': turns = number(optarg, NULL); break;
    case 's': seed = strtoull(optarg, NULL, 0); break;
    default: fprintf(stderr, "usage: %s [-n turns] [-s seed]\n", argv[0]); return 2;
  }
  memset(map, WALL, sizeof map);
  for (int i = 0; i < 9; i++) room(rnd(W - 12), rnd(H - 8), 5 + rnd(8), 4 + rnd(5));
  for (int i = 0; i < 20; i++) {
    struct thing *t = calloc(1, sizeof *t);
    if (!t) return perror("calloc"), 1;
    t->kind = &kinds[rnd(COUNT(kinds))];
    do t->at = (struct pos){rnd(W), rnd(H)}; while (!open_at(t->at) || at(t->at));
    t->hp = t->kind->hp;
    t->speed = 1 + rnd(4);
    t->asleep = t->kind->turn == sleeper;
    t->next = things;
    things = t;
  }
  for (long n = 0; n < turns; n++) {
    for (struct thing *t = things; t; t = t->next)
      if (t->hp > 0 && n % t->speed == 0) t->kind->turn(t);
    for (struct thing **p = &things; *p;) {
      struct thing *t = *p;
      if (t->hp > 0) { p = &t->next; continue; }
      *p = t->next;
      say("%s dies", t->kind->name);
      free(t);
    }
  }
  pthread_t th[4];
  for (size_t i = 0; i < COUNT(th); i++) pthread_create(&th[i], NULL, count, &sums[i]);
  for (size_t i = 0; i < COUNT(th); i++) pthread_join(th[i], NULL);
  size_t n = 0;
  for (struct thing *t = things; t; t = t->next) n++;
  struct thing **v = malloc((n + 1) * sizeof *v), **q = v;
  for (struct thing *t = things; t; t = t->next) *q++ = t;
  qsort(v, n, sizeof *v, by_hp);
  if (n) light(v[n - 1]->at, 9.5f, bright);
  double all = 0;
  for (int j = 0; j < H; j++, putchar('\n'))
    for (int i = 0; i < W; i++) {
      struct thing *t = at((struct pos){i, j});
      all += bright[j][i];
      putchar(t ? t->kind->glyph : bright[j][i] > 0.25f || map[j][i] == WALL ? ".#+~>"[map[j][i]] : ' ');
    }
  for (unsigned i = 0; i < COUNT(log_lines); i++) if (log_lines[i]) puts(log_lines[i]);
  printf("%zu left, light %.3f, %u events, %ld %#llx %s\n", n, all, events, sums[0] + sums[3],
         (unsigned long long)seed, turns ? strerror(errno) : "");
  free(v);
  return 0;
}
