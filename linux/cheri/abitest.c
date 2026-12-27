// Checks the pure-capability syscall ABI that docs/cheri-linux.md describes, as
// a purecap process sees it. Run it in the guest.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <setjmp.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/auxv.h>
#include <sys/epoll.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

#define PAGE 4096
#define ERESERVATION_ 192
#define tag(p) __builtin_cheri_tag_get((void *)(p))
#define base(p) ((uint32_t)__builtin_cheri_base_get((void *)(p)))
#define len(p) ((uint32_t)__builtin_cheri_length_get((void *)(p)))
#define addr(p) ((uint32_t)__builtin_cheri_address_get((void *)(p)))
#define perms(p) ((uint32_t)__builtin_cheri_perms_get((void *)(p)))
#define sealed(p) __builtin_cheri_sealed_get((void *)(p))
#define bound(p, n) __builtin_cheri_bounds_set(p, n)
#define keep(p, m) __builtin_cheri_perms_and(p, m)
#define untag(p) __builtin_cheri_tag_clear(p)
enum { W = 1, LM = 2, C = 0x20, VMEM = 0x40, ASR = 1 << 16, X = 1 << 17, R = 1 << 18 };

static int failures;
static void check(int ok, const char *what) {
  printf("%s %s\n", ok ? "ok  " : "FAIL", what);
  failures += !ok;
}
static void show(const char *what, const void *p) {
  printf("     %-10s %08x [%08x+%x) %s%s%s%s%s%s%s%s%s\n", what, addr(p), base(p), len(p),
         perms(p) & R ? "R" : "", perms(p) & W ? "W" : "", perms(p) & X ? "X" : "",
         perms(p) & C ? "C" : "", perms(p) & LM ? "+LM" : "", perms(p) & ASR ? "+ASR" : "",
         perms(p) & VMEM ? "+VMEM" : "", sealed(p) ? " sealed" : "", tag(p) ? "" : " untagged");
}
// A system call without libc in between, keeping whole capabilities.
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
#define P(x) ((uintptr_t)(x))

static sigjmp_buf env;
static volatile int got_code;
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
#define TRY(op) ({ int s_ = sigsetjmp(env, 1); if (!s_) { op; } s_; })

#define TRY_FAULT(e) (catch(SIGSEGV), TRY((void)*(volatile char *)&(e)) == SIGSEGV)

static char *map(size_t n, int prot) {
  char *p = mmap(0, n, prot, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  if (p == MAP_FAILED) { perror("mmap"); exit(2); }
  return p;
}

static void startup(int argc, char **argv, char **envp) {
  check(tag(argv) && len(argv) == (argc + 1) * 8u && base(argv) == addr(argv),
        "argv is bounded to argc + 1 pointers");
  check(tag(argv[0]) && len(argv[0]) == strlen(argv[0]) + 1, "argv[0] is bounded to its string");
  check(tag(envp) && len(envp) % 8 == 0, "envp is bounded too");
  void *rx = getauxptr(AT_CHERI_EXEC_RX_CAP), *rw = getauxptr(AT_CHERI_EXEC_RW_CAP);
  void *stack = getauxptr(AT_CHERI_STACK_CAP), *pcc = __builtin_cheri_program_counter_get();
  show("exec RX", rx); show("exec RW", rw); show("stack", stack); show("pcc", pcc);
  show("csp", __builtin_cheri_stack_get()); show("AT_RANDOM", getauxptr(AT_RANDOM));
  check(tag(rx) && (perms(rx) & (R | X)) == (R | X) && !(perms(rx) & W), "the RX capability cannot write");
  check(tag(rw) && (perms(rw) & (R | W)) == (R | W) && !(perms(rw) & X), "the RW capability cannot execute");
  check(!(perms(pcc) & (W | ASR)), "code can neither write through PCC nor reach system registers");
  check(tag(stack) && (perms(stack) & VMEM) && !(perms(__builtin_cheri_stack_get()) & VMEM),
        "the stack pointer does not own its mapping, AT_CHERI_STACK_CAP does");
  check(!tag(getauxptr(AT_CHERI_SEAL_CAP)) && !tag(getauxptr(AT_CHERI_CID_CAP)),
        "no sealing or compartment roots");
  uintptr_t ddc;
  __asm__("csrr %0, ddc" : "=C"(ddc));
  check(!tag(ddc), "DDC is null");
}

static void pointers(void) {
  int fd[2];
  char *buf = malloc(64), *b16 = bound(buf, 16);
  memset(buf, 'x', 64);
  if (pipe(fd)) exit(2);
  check(sys(SYS_write, fd[1], P(b16), 16, 0, 0, 0) == 16, "write() within bounds");
  check(sys(SYS_write, fd[1], P(untag(b16)), 16, 0, 0, 0) == -EFAULT, "an untagged pointer is EFAULT");
  check(sys(SYS_write, fd[1], P(addr(buf)), 16, 0, 0, 0) == -EFAULT, "so is an integer");
  intptr_t r = sys(SYS_write, fd[1], P(b16), 17, 0, 0, 0);
  check(r == -EFAULT || r == 16, "write() stops at the bounds");
  check(sys(SYS_read, fd[0], P(keep(b16, ~W)), 16, 0, 0, 0) == -EFAULT, "read() into memory without W");
  check(sys(SYS_write, fd[1], P(keep(b16, ~R)), 16, 0, 0, 0) == -EFAULT, "write() from memory without R");
  check(sys(SYS_write, fd[1], P(__builtin_cheri_seal_entry(getauxptr(AT_CHERI_EXEC_RX_CAP))), 16, 0, 0, 0)
        == -EFAULT, "a sealed pointer");
  struct iovec iov[2] = {{b16, 16}, {untag(b16), 16}};
  check(sys(SYS_writev, fd[1], P(iov), 1, 0, 0, 0) == 16, "writev(): pointers in structs are capabilities");
  iov[0].iov_base = untag(b16);
  check(sys(SYS_writev, fd[1], P(iov), 1, 0, 0, 0) == -EFAULT, "and are checked");
  check(sizeof(struct iovec) == 16 && offsetof(struct iovec, iov_len) == 8, "struct iovec is 16 bytes");
  // Only the address of an integer argument counts.
  check(sys(SYS_write, P(__builtin_cheri_address_set(buf, fd[1])), P(b16), 1, 0, 0, 0) == 1,
        "integer arguments use the address");
  check(sys(SYS_openat, AT_FDCWD, P(bound((char *)"/dev/null", 5)), 0, 0, 0, 0) == -EFAULT,
        "a string that runs past its bounds");
  close(fd[0]); close(fd[1]);
  free(buf);
  // Bounds for this much need an alignment of 2 MB, which is more than musl's 16-bit offsets reach.
  size_t big = 129 << 20;
  if ((buf = malloc(big))) buf[big - 1] = 'x'; // there may not be as much memory
  check(!buf || (len(buf) >= big && buf[big - 1] == 'x'), "malloc() of 129 MB");
  free(buf);
}

static void memory(void) {
  char *p = map(3 * PAGE, PROT_READ | PROT_WRITE);
  show("mmap RW", p);
  check(tag(p) && base(p) == addr(p) && len(p) == 3 * PAGE, "mmap() returns a bounded capability");
  check((perms(p) & (R | W | X | C | VMEM)) == (R | W | C | VMEM), "with the permissions of prot, and VMEM");
  char *ro = map(PAGE, PROT_READ);
  check((perms(ro) & (R | W | X)) == R, "PROT_READ gives no W");
  size_t big = 0x101000;
  char *q = map(big, PROT_READ | PROT_WRITE);
  show("mmap 1M+4K", q);
  check(tag(q) && base(q) == addr(q) && len(q) == __builtin_cheri_round_representable_length(big),
        "a large length rounds up to what a capability can bound");
  check(munmap(q, big) == 0, "munmap() by the owner");
  char *r = map(4 * PAGE, PROT_READ | PROT_WRITE);
  check(munmap(r + PAGE, PAGE) == 0 && TRY_FAULT(r[PAGE]) && !TRY_FAULT(r[2 * PAGE]), "of any pages in the range");
  check(mmap((void *)(uintptr_t)addr(r + PAGE), PAGE, PROT_READ, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
            == MAP_FAILED && errno == ERESERVATION_, "the hole stays reserved");
  check(mmap(r + PAGE, PAGE, PROT_READ | PROT_WRITE, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0) == MAP_FAILED
        && errno == ENOMEM, "even for its owner");
  check(munmap(untag(p), PAGE) == -1 && errno == EINVAL, "munmap() needs a valid capability");
  check(munmap(keep(p, ~VMEM), PAGE) == -1 && errno == EINVAL, "with VMEM");
  check(munmap(bound(p, 64), PAGE) == -1 && errno == EINVAL, "that covers the range");
  check(mprotect(keep(p, ~VMEM), PAGE, PROT_READ) == -1, "so does mprotect()");
  check(mprotect(p, PAGE, PROT_READ | PROT_EXEC) == -1, "which cannot add what the capability lacks");
  p[0] = 7;
  check(mprotect(p, PAGE, PROT_READ) == 0 && p[0] == 7, "but can take away");
  catch(SIGSEGV);
  check(TRY(p[0] = 1) == SIGSEGV && got_code == SEGV_ACCERR, "and the page table enforces that");
  char *max = mmap(0, PAGE, PROT_READ | (PROT_READ | PROT_WRITE) << 16, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  check(tag(max) && perms(max) & W && mprotect(max, PAGE, PROT_READ | PROT_WRITE) == 0,
        "PROT_MAX() asks for permissions to use later");
  char *xo = map(PAGE, PROT_EXEC);
  check((perms(xo) & (R | X | W)) == (R | X) && TRY_FAULT(*xo), "PROT_EXEC alone gives R too, but the page has none");
  char *fixed = mmap(p + PAGE, PAGE, PROT_READ | PROT_WRITE, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  check(tag(fixed) && addr(fixed) == addr(p) + PAGE, "MAP_FIXED through an owning capability");
  void *steal = mmap((void *)(uintptr_t)addr(p), PAGE, PROT_READ, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
  check(steal == MAP_FAILED && errno == ERESERVATION_, "MAP_FIXED over someone's mapping by address");
  check(sys(SYS_brk, 0, 0, 0, 0, 0, 0) == -ENOSYS, "there is no brk()");
  char *g = map(4 * PAGE, PROT_READ | PROT_WRITE);
  *(void **)g = p;
  char *moved = mremap(g, 4 * PAGE, 8 * PAGE, MREMAP_MAYMOVE);
  check(tag(moved) && len(moved) == 8 * PAGE && *(void **)moved == p && tag(*(void **)moved),
        "mremap() returns new bounds and keeps tags");
  check(munmap(moved, 8 * PAGE) == 0 && TRY(*(volatile char *)moved) == SIGSEGV, "gone after munmap()");
}

// Whether a mapping keeps the tag of a capability stored in it.
static int report(const char *what, void *volatile *p, void *q) {
  int s = TRY(p[0] = q), t = !s && tag(p[0]);
  printf("     %s: %s, perms %x\n", what, s ? "storing a tag faults" : t ? "holds tags" : "drops tags", perms(p) & 0x700ff);
  return t;
}

static void tags(void) {
  int fd[2], st;
  void *buf[2] = {&fd, &st}, *out[2] = {&fd, &st};
  if (pipe(fd)) exit(2);
  check(write(fd[1], buf, sizeof buf) == 16 && read(fd[0], out, 16) == 16 && addr(out[0]) == addr(&fd)
        && !tag(out[0]) && !tag(out[1]), "tags do not go through a pipe");
  void **m = (void **)map(PAGE, PROT_READ | PROT_WRITE);
  m[0] = &st; m[1] = (void *)printf;
  pid_t pid = fork();
  if (!pid) {
    int ok = tag(m[0]) && tag(m[1]);
    m[2] = m[0];                     // copy on write
    _exit(!(ok && tag(m[0]) && tag(m[2])));
  }
  m[3] = m[0];
  waitpid(pid, &st, 0);
  check(st == 0 && tag(m[0]) && tag(m[1]) && tag(m[3]), "tags survive fork and copy on write");
  void *volatile *sh = mmap(0, PAGE, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
  report("shared anonymous memory", sh, &st);
  int f = open("/tmp/abi", O_RDWR | O_CREAT | O_TRUNC, 0600);
  if (f < 0 || ftruncate(f, PAGE)) exit(2);
  void *volatile *fs = mmap(0, PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, f, 0);
  check(!(perms(fs) & C) && !report("shared file mapping", fs, &st), "a shared file mapping holds no tags");
  void *volatile *fp = mmap(0, PAGE, PROT_READ | PROT_WRITE, MAP_PRIVATE, f, 0);
  check(perms(fp) & C && report("private file mapping", fp, &st), "a private one does");
  char *code = mmap(0, PAGE, PROT_READ | PROT_EXEC, MAP_SHARED, f, 0);
  check(tag(code) && (perms(code) & (R | X)) == (R | X), "PROT_EXEC gives X");
  close(f);
  // Pointers the kernel only keeps come back whole.
  int ep = epoll_create1(0);
  struct epoll_event ev = {.events = EPOLLIN, .data.ptr = m}, back = {0};
  check(sizeof ev == 16, "struct epoll_event is 16 bytes");
  epoll_ctl(ep, EPOLL_CTL_ADD, fd[0], &ev);
  if (write(fd[1], "x", 1) != 1) exit(2);
  check(epoll_wait(ep, &back, 1, 1000) == 1 && back.data.ptr == m && tag(back.data.ptr) && len(back.data.ptr) == PAGE,
        "epoll returns the capability it was given");
  ev.data.u64 = 0x1122334455667788ull;
  epoll_ctl(ep, EPOLL_CTL_MOD, fd[0], &ev);
  check(epoll_wait(ep, &back, 1, 1000) == 1 && back.data.u64 == 0x1122334455667788ull && !tag(back.data.ptr),
        "and all 64 bits of a u64");
  close(ep); close(fd[0]); close(fd[1]);
}

static void *volatile sig_ptr;
static ucontext_t *volatile sig_uc;
static void on_queue(int sig, siginfo_t *si, void *uc) { (void)sig; sig_ptr = si->si_value.sival_ptr; sig_uc = uc; }
static void skip(int sig, siginfo_t *si, void *uc) {
  (void)sig;
  got_addr = si->si_addr; got_code = si->si_code;
  ((ucontext_t *)uc)->uc_mcontext.__gregs[REG_PC] += 4;
}
static void signals(void) {
  struct sigaction sa = {.sa_sigaction = on_queue, .sa_flags = SA_SIGINFO}, old;
  sigaction(SIGUSR1, &sa, 0);
  sigaction(SIGUSR1, 0, &old);
  check(tag(old.sa_sigaction) && old.sa_sigaction == on_queue, "sigaction() keeps the handler's capability");
  char *p = malloc(24);
  sigqueue(getpid(), SIGUSR1, (union sigval){.sival_ptr = p});
  check(sig_ptr == p && tag(sig_ptr), "sigqueue() to oneself delivers a capability");
  check(tag(sig_uc) && !(perms(sig_uc) & VMEM), "the context is on the stack");
  sig_ptr = 0;
  timer_t timer;
  struct sigevent se = {.sigev_notify = SIGEV_SIGNAL, .sigev_signo = SIGUSR1, .sigev_value.sival_ptr = p};
  struct itimerspec soon = {.it_value.tv_nsec = 1000000};
  if (timer_create(CLOCK_MONOTONIC, &se, &timer) || timer_settime(timer, 0, &soon, 0)) exit(2);
  while (!sig_ptr) {}
  check(sig_ptr == p && tag(sig_ptr), "so does a POSIX timer");
  timer_delete(timer);
  sig_ptr = 0;
  pid_t pid = fork();
  if (!pid) _exit(sigqueue(getppid(), SIGUSR1, (union sigval){.sival_ptr = p}) != 0);
  while (waitpid(pid, 0, 0) < 0) {}
  while (!sig_ptr) {}
  check(addr(sig_ptr) == addr(p) && !tag(sig_ptr), "sigqueue() from another process delivers the address only");

  // Capability faults are signals like any other, and can be resumed.
  sa.sa_sigaction = skip;
  sigaction(SIGSEGV, &sa, 0);
  char *q = bound(p, 8);
  register uintptr_t live __asm__("cs2") = P(p);
  register uintptr_t fn __asm__("cs3") = P(on_queue);
  got_code = 0;
  __asm__ volatile(".option push; .option norvc; sb zero, 8(%1); .option pop" : "+C"(live), "+C"(fn) : "C"(q) : "memory");
  printf("     out of bounds: si_code %d, si_addr %08x\n", got_code, addr(got_addr));
  check(got_code >= SEGV_CAPTAGERR && got_code <= SEGV_CAPACCESSERR, "an out-of-bounds store is SIGSEGV");
  check((void *)live == p && tag(live) && len(live) == len(p), "sigreturn restores whole registers");
  check(fn == P(on_queue) && tag(fn) && sealed(fn), "and sealed ones");
  got_code = 0;
  __asm__ volatile(".option push; .option norvc; lw zero, 0(%0); .option pop" :: "C"(untag(p)));
  check(got_code >= SEGV_CAPTAGERR && got_code <= SEGV_CAPACCESSERR, "so is a load through an untagged pointer");
  catch(SIGILL);
  check(TRY(__asm__ volatile("csrr t0, sstatus" ::: "t0")) == SIGILL, "a supervisor CSR is SIGILL");
  free(p);
  static char alt[16384];
  stack_t ss = {.ss_sp = alt, .ss_size = sizeof alt}, oss;
  sigaltstack(&ss, 0);
  sigaltstack(0, &oss);
  check(oss.ss_sp == alt && tag(oss.ss_sp), "sigaltstack() keeps the stack's capability");
  sa.sa_sigaction = on_queue; sa.sa_flags = SA_SIGINFO | SA_ONSTACK;
  sigaction(SIGUSR1, &sa, 0);
  sigqueue(getpid(), SIGUSR1, (union sigval){.sival_int = 5});
  check(base(sig_uc) >= base(alt) && base(sig_uc) + len(sig_uc) <= base(alt) + sizeof alt, "and the handler runs in its bounds");
}

static void wide(void) {
  // 64-bit integers take two registers, low half first.
  int f = open("/tmp/wide", O_RDWR | O_CREAT | O_TRUNC, 0600);
  uint64_t at = 0x123456789ull;
  check(pwrite(f, "hi", 2, at) == 2, "pwrite() at 4.5 GiB");
  struct stat st;
  check(fstat(f, &st) == 0 && st.st_size == (off_t)at + 2, "is seen by fstat()");
  char b[3] = "";
  check(lseek(f, at, SEEK_SET) == (off_t)at && read(f, b, 2) == 2 && !strcmp(b, "hi"), "and by lseek()");
  check(ftruncate(f, at - 5) == 0 && lseek(f, 0, SEEK_END) == (off_t)at - 5, "ftruncate()");
  close(f); unlink("/tmp/wide");
  struct timespec t;
  check(sizeof t == 16 && clock_gettime(CLOCK_REALTIME, &t) == 0 && t.tv_nsec < 1000000000, "64-bit time");
}

static __thread int tls = 5;
static void *thread(void *arg) { tls++; return tls == 6 && tag(arg) ? arg : 0; }
static void threads(void) {
  pthread_t t;
  int x;
  void *r = 0;
  pthread_create(&t, 0, thread, &x);
  pthread_join(t, &r);
  check(r == &x && tag(r) && tls == 5, "clone() with a stack, TLS and argument");
  int fd[2];
  char out[32] = "";
  if (pipe(fd)) exit(2);
  pid_t pid = fork();
  if (!pid) {
    char *av[] = {"abitest", "echo", "a b", 0}, *ev[] = {"K=v", 0};
    dup2(fd[1], 1);
    execve("/proc/self/exe", av, ev);
    _exit(9);
  }
  close(fd[1]);
  int st;
  waitpid(pid, &st, 0);
  if (read(fd[0], out, 31) < 0) exit(2);
  check(st == 0 && !strcmp(out, "a b v\n"), "execve() with argv and envp");
  // The same program, without the flag that says it is purecap.
  int in = open("/proc/self/exe", O_RDONLY), o = open("/tmp/plain", O_WRONLY | O_CREAT | O_TRUNC, 0700);
  static char part[4096];
  uint32_t flags;
  for (ssize_t n; (n = read(in, part, sizeof part)) > 0;) if (write(o, part, n) != n) exit(2);
  pread(in, &flags, 4, 36);
  flags &= ~0x40u;
  check(pwrite(o, &flags, 4, 36) == 4 && close(o) == 0 && execl("/tmp/plain", "plain", "echo", "x", (char *)0) == -1
        && errno == ENOEXEC, "an ELF file without EF_RISCV_RVY is ENOEXEC");
  unlink("/tmp/plain");
  char *bad[] = {"x", untag("y"), 0};
  check(execve("/proc/self/exe", bad, 0) == -1 && errno == EFAULT, "execve() checks the pointers in argv");
}

// memcpy(), memmove() and memcmp() go by words where they can. With bounds around just what
// they are to touch, an access to anything else faults.
static void copies(void) {
  static unsigned char from[256], to[256], want[256];
  void *(*volatile copy)(void *, const void *, size_t) = memcpy;
  void *(*volatile move)(void *, const void *, size_t) = memmove;
  int (*volatile compare)(const void *, const void *, size_t) = memcmp;
  int bad[3] = {0};
  for (int i = 0; i < 256; i++) from[i] = i * 7 + (i >> 5);
  for (int a = 0; a < 8; a++) for (int b = 0; b < 8; b++) for (int n = 0; n < 90; n++) {
    const unsigned char *s = __builtin_cheri_bounds_set_exact(from + 64 + a, n);
    unsigned char *d = __builtin_cheri_bounds_set_exact(to + 64 + b, n);
    memset(to, 0xee, 256);
    memset(want, 0xee, 256);
    for (int i = 0; i < n; i++) want[64 + b + i] = from[64 + a + i];
    bad[0] += copy(d, s, n) != d;
    for (int i = 0; i < 256; i++) bad[0] += to[i] != want[i];
    bad[1] += compare(s, d, n) != 0;
    for (int i = n % 5; i < n; i += 5) {
      d[i]++;
      bad[1] += (compare(s, d, n) < 0) != (s[i] < d[i]) || !compare(s, d, n) || compare(s, d, i);
      d[i]--;
    }
    // Over itself, in both directions.
    for (int i = 0; i < 256; i++) to[i] = want[i] = from[i];
    for (int i = 0; i < n; i++) want[64 + 4 * b + i] = from[64 + 3 * a + i];
    move(to + 64 + 4 * b, to + 64 + 3 * a, n);
    for (int i = 0; i < 256; i++) bad[2] += to[i] != want[i];
  }
  check(!bad[0], "memcpy() of any alignment and length");
  check(!bad[1], "memcmp() of any alignment and length");
  check(!bad[2], "memmove() of any alignment and length");
}

int main(int argc, char **argv, char **envp) {
  if (argc == 3) return printf("%s %s\n", argv[2], getenv("K")) < 0;
  setvbuf(stdout, 0, _IOLBF, 0);
  startup(argc, argv, envp);
  pointers();
  memory();
  tags();
  signals();
  wide();
  threads();
  copies();
  printf("abitest: %d failed\n", failures);
  return failures != 0;
}
