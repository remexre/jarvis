// Checks malloc() and friends for purecap programs: bounds, what free() refuses, reuse,
// threads and memory that goes back. With the name of a load as its argument it runs that
// instead, for measuring.
#define _GNU_SOURCE
#include <cheriintrin.h>
#include <errno.h>
#include <malloc.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

static int failures;
#define CHECK(what, ok) do { \
    int ok_ = !!(ok); \
    printf("%s %s\n", ok_ ? "ok  " : "FAIL", what); \
    failures += !ok_; \
  } while (0)

static _Thread_local uint32_t seed = 1;
static uint32_t rnd(void) {
  seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
  return seed;
}
// Mostly small, as programs have them.
static size_t some_size(void) {
  uint32_t r = rnd();
  int k = r >> 28;
  r &= 0xfffffff;
  return k < 11 ? r % 200 : k < 14 ? r % 3000 : k < 15 ? r % 30000 : r % 300000;
}

// A pointer has the bounds that were asked for, or the next that there are.
static int exact(void *p, size_t n) {
  return p && cheri_tag_get(p) && cheri_length_get(p) == cheri_representable_length(n) &&
    cheri_base_get(p) == cheri_address_get(p) && !(cheri_address_get(p) & 15);
}
static size_t rss(void) {
  int pages = 0;
  FILE *f = fopen("/proc/self/statm", "r");
  if (!f || fscanf(f, "%*d %d", &pages) != 1) return 0;
  fclose(f);
  return pages * 4096u;
}
static int zero(const unsigned char *p, size_t n) {
  for (size_t i = 0; i < n; i++) if (p[i]) return 0;
  return 1;
}

// Whether a child crashes that does this. It says so itself, or the kernel would log it.
static void crashed(int sig) {
  _exit(99);
}
#define DIES(op) ({ \
    fflush(stdout); \
    pid_t pid_ = fork(); \
    int s_; \
    if (!pid_) { \
      signal(SIGSEGV, crashed); signal(SIGILL, crashed); signal(SIGTRAP, crashed); signal(SIGBUS, crashed); \
      op; \
      _exit(0); \
    } \
    waitpid(pid_, &s_, 0); \
    s_ != 0; \
  })

struct live { unsigned char *p; size_t n; unsigned char fill; };
static int intact(struct live *l) {
  size_t n = l->n;
  // Its ends, and some of the rest.
  for (size_t i = 0; i < n; i += i < 64 || n - i <= 64 ? 1 : (n - i - 64 < 97 ? n - i - 64 : 97))
    if (l->p[i] != l->fill) return 0;
  return 1;
}
// Random calls on `count` blocks. Counts what is wrong.
static int stress(struct live *live, int count, int steps) {
  int bad = 0;
  for (int i = 0; i < steps; i++) {
    struct live *l = &live[rnd() % count];
    size_t n = some_size();
    if (l->p) bad += !intact(l);
    switch (rnd() % 8) {
    case 0: case 1: case 2:
      if (l->p) {
        size_t old = l->n;
        void *q = realloc(l->p, n);
        l->p = q;
        l->n = n < old ? n : old;
        bad += !exact(q, n) || !intact(l);
        l->n = n;
        break;
      }
      // fallthrough
    case 3:
      free(l->p);
      l->n = n;
      l->p = calloc(1, n);
      bad += !exact(l->p, n) || !zero(l->p, n);
      break;
    case 4: {
      size_t align = 16u << rnd() % 11;
      free(l->p);
      l->n = n;
      l->p = aligned_alloc(align, n);
      bad += !exact(l->p, n) || cheri_address_get(l->p) % align;
      break;
    }
    case 5:
      free(l->p);
      l->p = 0;
      continue;
    default:
      free(l->p);
      l->n = n;
      l->p = malloc(n);
      bad += !exact(l->p, n);
    }
    l->fill = rnd();
    memset(l->p, l->fill, l->n);
  }
  return bad;
}
static void drop_all(struct live *live, int count) {
  for (int i = 0; i < count; i++) free(live[i].p), live[i].p = 0;
}

// Threads that also free each other's blocks.
static void *_Atomic box[64];
static void *thread(void *arg) {
  struct live *live = calloc(100, sizeof *live);
  seed = 77 + (uintptr_t)arg;
  int bad = 0;
  for (int i = 0; i < 20; i++) {
    bad += stress(live, 100, 50);
    for (int j = 0; j < 64; j++) {
      size_t *p = malloc(sizeof *p + rnd() % 100), *q;
      *p = 0x1234567;
      q = atomic_exchange(&box[rnd() % 64], p);
      if (q) bad += *q != 0x1234567, free(q);
    }
  }
  drop_all(live, 100);
  free(live);
  return (void *)(uintptr_t)bad;
}

static sigjmp_buf env;
static int code;
static void handler(int sig, siginfo_t *si, void *ctx) {
  code = si->si_code;
  siglongjmp(env, 1);
}
#define FAULTS(op) ({ code = 0; if (!sigsetjmp(env, 1)) { op; } code == 14; })

struct tree { struct tree *l, *r; int n; };
static struct tree *grow(int d) {
  struct tree *t = malloc(sizeof *t);
  t->l = t->r = 0;
  if (d) t->l = grow(d - 1), t->r = grow(d - 1);
  return t;
}
static void fell(struct tree *t) {
  if (t) fell(t->l), fell(t->r), free(t);
}

static void load(const char *name) {
  static void *live[4096];
  if (!strcmp(name, "pairs")) {
    for (int i = 0; i < 100000; i++) {
      void *volatile p = malloc(32);
      free(p);
    }
  } else if (!strcmp(name, "mixed")) {
    // 100,000 of some_size() up to 3000, among 4096.
    for (int i = 0; i < 100000; i++) {
      uint32_t r = rnd();
      void **p = &live[r % 4096];
      free(*p);
      *p = calloc(1, (r >> 12) % ((r >> 28) < 13 ? 200 : 3000));
    }
  } else if (!strcmp(name, "tree")) {
    for (int i = 0; i < 6; i++) fell(grow(13));
  } else if (!strcmp(name, "realloc")) {
    for (int i = 0; i < 200; i++) {
      char *p = 0;
      for (int n = 16; n < 60000; n += n / 2) p = realloc(p, n);
      free(p);
    }
  } else if (!strcmp(name, "pages")) {
    // Buffers of 5 to 100 KiB, of which some is used.
    for (int i = 0; i < 10000; i++) {
      uint32_t r = rnd();
      char **p = (char **)&live[r % 16];
      free(*p);
      *p = malloc(5000 + (r >> 8) % 95000);
      **p = 1;
    }
  } else if (!strcmp(name, "large")) {
    for (int i = 0; i < 2000; i++) {
      char *volatile p = malloc(200000 + i * 64);
      *p = 1;
      free(p);
    }
  } else if (!strcmp(name, "none")) {
    for (volatile int i = 0; i < 100000; i++) { }
  } else {
    fprintf(stderr, "malloctest: no load %s\n", name);
    exit(2);
  }
  FILE *f = fopen("/proc/self/status", "r");
  char line[80];
  while (f && fgets(line, sizeof line, f))
    if (!strncmp(line, "VmHWM:", 6)) printf("%s: %s", name, line);
}

int main(int argc, char **argv) {
  if (argc > 1) return load(argv[1]), 0;

  int bad = 0;
  void *all[1200];
  for (int n = 0; n < 1200; n++) bad += !exact(all[n] = malloc(n), n);
  for (int n = 0; n < 1200; n++) free(all[n]);
  for (size_t n = 1200; n < 100 << 20; n += n / 7) {
    char *p = malloc(n);
    bad += !exact(p, n);
    p[0] = p[cheri_length_get(p) - 1] = 1;
    free(p);
  }
  CHECK("bounds are exact, or the least that there are", !bad);
  CHECK("a pointer cannot run its block or change the mapping",
    !(cheri_perms_get(malloc(100)) & (CHERI_PERM_EXECUTE | 1 << 6)));

  struct sigaction sa = {.sa_sigaction = handler, .sa_flags = SA_SIGINFO}, old;
  sigaction(SIGSEGV, &sa, &old);
  char *volatile p = malloc(10);
  p[0] = p[9] = 1;
  CHECK("the byte after malloc(10) cannot be written", FAULTS(p[10] = 1));
  CHECK("nor the one before", FAULTS(p[-1] = 1));
  p = realloc(p, 12);
  p[11] = 1;
  CHECK("nor the one after realloc() to 12", FAULTS(p[12] = 1));
  sigaction(SIGSEGV, &old, 0);

  // What free() takes is the pointer that malloc() returned.
  char *volatile a = malloc(100), *volatile b = malloc(100);
  CHECK("free() twice", DIES(free(a); free(a)));
  CHECK("free() twice, with another in between", DIES(free(a); free(b); free(a)));
  CHECK("free() twice, of 10,000 bytes", DIES(a = malloc(10000); free(a); free(a)));
  CHECK("free() twice, of 1 MiB", DIES(a = malloc(1 << 20); free(a); free(a)));
  CHECK("free() after realloc() moved it", DIES(b = realloc(a, 5000); free(a)));
  CHECK("free() of the old pointer after realloc() in place", DIES(b = realloc(a, 99); free(a)));
  CHECK("free() in the middle", DIES(free(a + 16)));
  CHECK("free() in the middle of 100,000 bytes", DIES(a = malloc(100000); free(a + 8192)));
  CHECK("free() with less than its bounds", DIES(free(cheri_bounds_set(a, 50))));
  CHECK("free() without its permissions", DIES(free(cheri_perms_clear(a, CHERI_PERM_WRITE))));
  CHECK("free() without its tag", DIES(free(cheri_tag_clear(a))));
  CHECK("free() of a variable", DIES(a = (char *)&bad; free(a)));
  CHECK("free() of a constant", DIES(free((void *)"hello")));
  CHECK("free() of memory from mmap()", DIES(a = mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0); free(a)));
  CHECK("realloc() after free()", DIES(free(a); a = realloc(a, 200)));
  CHECK("none of that for a good pointer", !DIES(free(a); free(b)));
  int tags = 0;
  for (int k = 0; k < 3; k++) {
    for (int i = 0; i < 300; i++) {
      all[i] = malloc(64);
      if (k) for (int j = 0; j < 8; j++) tags += cheri_tag_get(((void **)all[i])[j]);
      memset(all[i], 0, 64);
    }
    for (int i = 0; i < 300; i++) free(all[i]);
  }
  CHECK("malloc() leaves no pointer of its own in a block", !tags);

  void **q = malloc(4 * sizeof *q);
  for (int i = 0; i < 4; i++) q[i] = q;
  void **w = realloc(q, 100000);
  CHECK("realloc() keeps pointers", w[3] == q && cheri_tag_get(w[3]));
  w = realloc(w, 1000000);
  w = realloc(w, 3000000);
  CHECK("and does for large blocks", exact(w, 3000000) && cheri_tag_get(w[3]));
  free(w);
  CHECK("malloc_usable_size()", ({ p = malloc(33); size_t n = malloc_usable_size(p); free(p); n == 33; }));
  CHECK("malloc(0) is a pointer of its own", ({ a = malloc(0), b = malloc(0); int ok = a && b && a != b; free(a); free(b); ok; }));
  bad = 0;
  // Through variables, since clang knows malloc() and thinks that errno stays as it is.
  void *(*volatile m)(size_t) = malloc, *(*volatile c)(size_t, size_t) = calloc,
    *(*volatile r)(void *, size_t) = realloc, *(*volatile al)(size_t, size_t) = aligned_alloc;
#define NOMEM(op) (errno = 0, !(op) && errno == ENOMEM)
  for (size_t n = PTRDIFF_MAX; n < SIZE_MAX - (1 << 28); n += 1 << 28)
    bad += !NOMEM(m(n)) || !NOMEM(m(-1)) || !NOMEM(c(n, 3)) || !NOMEM(r(0, n)) || !NOMEM(al(4096, n)) || !NOMEM(al(1u << 31, 1 << 20));
  CHECK("too much is ENOMEM", !bad);
  p = malloc(130 << 20);
  CHECK("130 MiB, there and back", exact(p, 130 << 20) && (p[(130 << 20) - 1] = 1, free(p), 1));
  bad = 0;
  for (int k = 4; k < 24; k++) {
    void *m = 0;
    bad += posix_memalign(&m, 1u << k, 100) || !exact(m, 100) || cheri_address_get(m) & ((1u << k) - 1);
    free(m);
  }
  CHECK("posix_memalign() up to 8 MiB", !bad);

  static struct live live[1000];
  CHECK("20,000 random calls", !stress(live, 1000, 20000));
  drop_all(live, 1000);

  size_t before = rss();
  struct tree *t = grow(16);
  size_t full = rss();
  fell(t);
  size_t after = rss();
  CHECK("memory goes back to the system", full > before + (3 << 20) && after < (3 << 20));
  printf("     %zu KiB, %zu with 131,071 blocks of 24 bytes, %zu after\n", before >> 10, full >> 10, after >> 10);

  pthread_t th[4];
  for (int i = 0; i < 4; i++) pthread_create(&th[i], 0, thread, (void *)(uintptr_t)i);
  // A child of fork() has a working malloc(), whatever the threads were doing.
  int died = 0;
  for (int i = 0; i < 20; i++) {
    died += DIES(alarm(20); struct live l[10] = {0}; if (stress(l, 10, 20)) abort());
    usleep(3000);
  }
  bad = 0;
  for (int i = 0; i < 4; i++) {
    void *n;
    pthread_join(th[i], &n);
    bad += (uintptr_t)n;
  }
  CHECK("4 threads", !bad);
  CHECK("fork() meanwhile", !died);
  printf("malloctest: %d failed\n", failures);
  return !!failures;
}
