// Exercises what the hart and board give Linux: paging, faults, signals,
// atomics, timers and interrupts, as seen from a process. Run it in the guest.
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

#define PAGE 4096
static int failures;
static void check(int ok, const char *what) {
  printf("%s %s\n", ok ? "ok  " : "FAIL", what);
  failures += !ok;
}

static sigjmp_buf env;
static volatile sig_atomic_t got_code;
static void *volatile got_addr;
static void on_fault(int sig, siginfo_t *si, void *uc) {
  (void)uc;
  got_code = si->si_code;
  got_addr = si->si_addr;
  siglongjmp(env, sig);
}
static void catch(int sig) {
  struct sigaction sa = {.sa_sigaction = on_fault, .sa_flags = SA_SIGINFO | SA_NODEFER};
  sigaction(sig, &sa, 0);
}
// Runs `op` and gives the signal it raised, or 0.
#define TRY(op) ({ int s_ = sigsetjmp(env, 1); if (!s_) { op; } s_; })

static char *map(size_t n, int prot) {
  char *p = mmap(0, n, prot, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  if (p == MAP_FAILED) { perror("mmap"); exit(2); }
  return p;
}
static uint32_t mix(uint32_t x) {
  x ^= x << 13; x ^= x >> 17; x ^= x << 5;
  return x;
}

#ifdef __CHERI_PURE_CAPABILITY__
// It makes pointers out of integers. linux/cheri/abitest.c has what applies.
static void faults(void) {}
#else
static void faults(void) {
  catch(SIGSEGV); catch(SIGBUS); catch(SIGILL); catch(SIGTRAP);
  volatile int *null = (int *)16;
  check(TRY(*null) == SIGSEGV && got_addr == null && got_code == SEGV_MAPERR,
        "load from an unmapped page");
  check(TRY(*null = 1) == SIGSEGV && got_addr == null, "store to an unmapped page");
  volatile int *kernel = (int *)0xc0400000;
  check(TRY(*kernel) == SIGSEGV && got_addr == kernel, "load from the kernel's half");

  char *p = map(2 * PAGE, PROT_READ | PROT_WRITE);
  p[0] = 1;
  mprotect(p, PAGE, PROT_READ);
  check(TRY(p[4] = 2) == SIGSEGV && got_addr == p + 4 && got_code == SEGV_ACCERR && p[0] == 1,
        "store to a read-only page");
  mprotect(p, PAGE, PROT_NONE);
  check(TRY(*(volatile char *)p) == SIGSEGV && got_code == SEGV_ACCERR, "load from PROT_NONE");
  mprotect(p, PAGE, PROT_READ | PROT_WRITE);
  p[0]++;
  check(p[0] == 2, "contents survive mprotect");

  // Self-modified code, run from a page that was data a moment ago.
  uint32_t *code = (uint32_t *)(p + PAGE);
  int (*fn)(void) = (int (*)(void))code;
  code[0] = 0x02a00513; code[1] = 0x00008067;  // li a0, 42; ret
  check(TRY(fn()) == SIGSEGV && got_addr == code, "fetch from a page without X");
  mprotect(code, PAGE, PROT_READ | PROT_EXEC);
  __builtin___clear_cache((char *)code, (char *)(code + 2));
  check(fn() == 42, "run generated code");

  check(TRY(__asm__ volatile("unimp")) == SIGILL, "illegal instruction");
  // yaddi x0, x0, 0: the kernel leaves CHERI off for user mode.
  check(TRY(__asm__ volatile(".insn i 0x7b, 4, x0, x0, 0")) == SIGILL, "CHERI is off");
  check(TRY(__asm__ volatile("csrr t0, sstatus" ::: "t0")) == SIGILL, "supervisor CSR");
  check(TRY(__asm__ volatile("ebreak")) == SIGTRAP, "ebreak");

  // A word across two pages, the second one missing.
  char *q = map(2 * PAGE, PROT_READ | PROT_WRITE);
  uint32_t v = 0x11223344, w;
  memcpy(&w, &v, 4);
  __asm__ volatile("sw %1, 0(%0)" :: "r"(q + PAGE - 2), "r"(v) : "memory");
  __asm__ volatile("lw %0, 0(%1)" : "=r"(w) : "r"(q + PAGE - 2) : "memory");
  check(w == v && (uint8_t)q[PAGE] == 0x22, "misaligned word across pages");
  munmap(q + PAGE, PAGE);
  int s = TRY(__asm__ volatile("lw t0, 0(%0)" :: "r"(q + PAGE - 2) : "t0"));
  check(s == SIGSEGV && got_addr == q + PAGE, "the same with half of it unmapped");
}
#endif

static void paging(void) {
  // Far more pages than the TLB holds, touched in a scattered order.
  size_t pages = 4096;
  uint32_t *m = (uint32_t *)map(pages * PAGE, PROT_READ | PROT_WRITE);
  for (size_t i = 0; i < pages; i++) m[(i * 1657 % pages) * 1024 + i % 1024] = mix(i + 1);
  int ok = 1;
  for (size_t i = 0; i < pages; i++) ok &= m[(i * 1657 % pages) * 1024 + i % 1024] == mix(i + 1);
  check(ok, "16 MiB of demand-zero pages");

  // Copy on write, both ways round.
  int fd[2];
  if (pipe(fd)) exit(2);
  pid_t pid = fork();
  if (!pid) {
    uint32_t sum = 0;
    char go;
    for (size_t i = 0; i < pages; i += 3) m[i * 1024 + 5] = i;
    if (read(fd[0], &go, 1) != 1) _exit(3);
    for (size_t i = 0; i < pages; i++) sum += m[(i * 1657 % pages) * 1024 + i % 1024] != mix(i + 1);
    // The parent's writes must not show; our own clobbered at most a few.
    for (size_t i = 0; i < pages; i++) if (m[i * 1024 + 7] == 0xdeadbeef) _exit(4);
    for (size_t i = 0; i < pages; i += 3) if (m[i * 1024 + 5] != i) _exit(5);
    _exit(sum > 8);
  }
  for (size_t i = 0; i < pages; i++) m[i * 1024 + 7] = 0xdeadbeef;
  if (write(fd[1], "x", 1) != 1) exit(2);
  int st;
  waitpid(pid, &st, 0);
  check(st == 0, "copy on write after fork, seen by the child");
  ok = 1;
  for (size_t i = 0; i < pages; i++)
    if (i % 1024 != 7) ok &= m[(i * 1657 % pages) * 1024 + i % 1024] == mix(i + 1);
  check(ok, "the same, seen by the parent");

  char *big = mremap(m, pages * PAGE, 2 * pages * PAGE, MREMAP_MAYMOVE);
  check(big != MAP_FAILED && ((uint32_t *)big)[1024 + 7] == 0xdeadbeef, "mremap");
  munmap(big, 2 * pages * PAGE);
  catch(SIGSEGV);
  check(TRY(*(volatile char *)big) == SIGSEGV, "gone after munmap");

  uint32_t *sh = mmap(0, PAGE, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
  if (!fork()) { sh[3] = 77; _exit(0); }
  wait(&st);
  check(sh[3] == 77, "shared mapping");
}

static atomic_uint counter;
static unsigned plain;
static pthread_mutex_t mu = PTHREAD_MUTEX_INITIALIZER;
static __thread unsigned tls;
static void *adder(void *arg) {
  for (int i = 0; i < 20000; i++) {
    atomic_fetch_add(&counter, 1);
    unsigned old = atomic_load(&counter);
    while (!atomic_compare_exchange_weak(&counter, &old, old + 1)) {}
    pthread_mutex_lock(&mu);
    plain++;
    if (i % 500 == 0) sched_yield();
    pthread_mutex_unlock(&mu);
    tls++;
  }
  return (void *)(uintptr_t)(tls + (uintptr_t)arg);
}
static void threads(void) {
  pthread_t t[4];
  int ok = 1;
  for (long i = 0; i < 4; i++) pthread_create(&t[i], 0, adder, (void *)i);
  for (long i = 0; i < 4; i++) {
    void *r;
    pthread_join(t[i], &r);
    ok &= (long)r == 20000 + i;
  }
  check(ok && counter == 160000 && plain == 80000, "4 threads: AMOs, LR/SC, futexes, TLS");
}

static volatile sig_atomic_t alarms;
static void on_alarm(int s) { (void)s; alarms++; }
static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec + t.tv_nsec / 1e9;
}
static void timers(void) {
  double a = now();
  struct timespec d = {0, 50000000};
  nanosleep(&d, 0);
  double slept = now() - a;
  check(slept >= 0.05 && slept < 5, "nanosleep");

  // Interrupted at arbitrary points, a computation must not notice.
  signal(SIGALRM, on_alarm);
  struct itimerval it = {{0, 10000}, {0, 10000}};
  uint32_t want = 0, x = 1;
  for (int i = 0; i < 2000000; i++) want += x = mix(x);
  setitimer(ITIMER_REAL, &it, 0);
  int ok = 1, rounds = 0;
  while (alarms < 20 && rounds++ < 2000) {
    uint32_t sum = 0;
    x = 1;
    for (int i = 0; i < 2000000; i++) sum += x = mix(x);
    ok &= sum == want;
  }
  memset(&it, 0, sizeof it);
  setitimer(ITIMER_REAL, &it, 0);
  check(ok && alarms >= 20, "20 timer signals during a computation");

  uint32_t lo, hi, hi2, prev = 0;
  ok = 1;
  for (int i = 0; i < 1000; i++) {
    do __asm__ volatile("rdtimeh %0; rdtime %1; rdtimeh %2" : "=r"(hi), "=r"(lo), "=r"(hi2));
    while (hi != hi2);
    ok &= hi > 0 || lo >= prev;
    prev = lo;
  }
  check(ok, "time never goes back");
}

static void soft_float(void) {
  volatile double a = 1.0, s = 0;
  for (int i = 1; i <= 1000; i++) s += a / i;
  double d = s;
  uint64_t bits;
  memcpy(&bits, &d, 8);
  check(bits == 0x401df11f45f4e618, "soft-float doubles, to the last bit");
}

static void processes(void) {
  int ok = 1;
  for (int i = 0; i < 100; i++) {
    int st;
    pid_t p = fork();
    if (!p) _exit(i & 63);
    waitpid(p, &st, 0);
    ok &= WIFEXITED(st) && WEXITSTATUS(st) == (i & 63);
  }
  check(ok, "100 forks");
  FILE *f = popen("cat /proc/self/maps | wc -l", "r");
  int n = 0;
  check(f && fscanf(f, "%d", &n) == 1 && n > 3 && pclose(f) == 0, "exec, pipes and /proc");
}

int main(void) {
  setvbuf(stdout, 0, _IOLBF, 0);
  faults();
  paging();
  threads();
  timers();
  soft_float();
  processes();
  printf("selftest: %d failed\n", failures);
  return failures != 0;
}
