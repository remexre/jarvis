// Checks what a debugger needs of ptrace, in the guest: registers as whole capabilities,
// memory with tags, software breakpoints, and what the kernel lets a debugger write.
#include <elf.h>
#include <errno.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/ptrace.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <unistd.h>

#define PTRACE_PEEKCAP 12
#define PTRACE_POKECAP 13
#define addr_of(p) ((uint32_t)__builtin_cheri_address_get((void *)(p)))

struct regs {
  uint64_t r[33];  // pcc, c1 to c31, ddc, without their tags
  uint64_t tags;
};
struct user_cap {
  uint64_t val;
  uint8_t tag, pad[7];
};

static int failed;
static void ok(int good, const char *what) {
  printf("%s %s\n", good ? "ok  " : "FAIL", what);
  failed += !good;
}

static int counter;
static char *volatile text = "a string";
__attribute__((noinline)) int twice(int x) {
  counter++;
  __asm__ volatile("");
  return 2 * x;
}

static int regs_get(int pid, struct regs *r) {
  struct iovec v = {r, sizeof *r};
  return ptrace(PTRACE_GETREGSET, pid, (void *)NT_PRSTATUS, &v) ? -1 : (int)v.iov_len;
}
static int regs_set(int pid, struct regs *r) {
  struct iovec v = {r, sizeof *r};
  return ptrace(PTRACE_SETREGSET, pid, (void *)NT_PRSTATUS, &v);
}
static int stop(int pid) {
  int s;
  if (waitpid(pid, &s, 0) != pid) return -1;
  return WIFSTOPPED(s) ? WSTOPSIG(s) : -1000 - s;
}
static int tag(struct regs *r, int i) { return r->tags >> i & 1; }
static uint32_t lo(struct regs *r, int i) { return (uint32_t)r->r[i]; }

// Whether any debugger may do what root may.
static int anybody(void) {
  FILE *f = fopen("/proc/sys/cheri/ptrace_forge_cap", "r");
  int on = f && getc(f) == '1';
  if (f) fclose(f);
  return on;
}

// Another user may debug its own programs, but only narrow the capabilities they hold.
static void unprivileged(void) {
  prctl(PR_SET_DUMPABLE, 1);  // changing the user turned that off
  int pid = fork();
  if (pid == 0) {
    ptrace(PTRACE_TRACEME, 0, 0, 0);
    raise(SIGSTOP);
    _exit(0);
  }
  struct regs r = {0}, r2;
  ok(stop(pid) == SIGSTOP && regs_get(pid, &r) == sizeof r, "another user: registers");
  r2 = r;
  r2.r[2] -= 16;
  regs_set(pid, &r2);
  regs_get(pid, &r2);
  ok(tag(&r2, 2), "another user: sp moved");
  r2.r[2] = 0;
  r2.tags &= ~4ull;
  regs_set(pid, &r2);
  regs_set(pid, &r);
  regs_get(pid, &r2);
  ok(!tag(&r2, 2) && tag(&r2, 1), "another user: a lost capability is lost");
  struct user_cap c = {r.r[2], 1}, old;
  ptrace(PTRACE_PEEKCAP, pid, (void *)(uintptr_t)addr_of(&text), &old);
  ptrace(PTRACE_POKECAP, pid, (void *)(uintptr_t)addr_of(&text), &c);
  ptrace(PTRACE_PEEKCAP, pid, (void *)(uintptr_t)addr_of(&text), &c);
  ok(old.tag && !c.tag && c.val == r.r[2], "another user: nor put into memory");
  ptrace(PTRACE_KILL, pid, 0, 0);
  waitpid(pid, NULL, 0);
}

int main(void) {
  setvbuf(stdout, NULL, _IONBF, 0);
  int pid = fork();
  if (pid == 0) {
    ptrace(PTRACE_TRACEME, 0, 0, 0);
    raise(SIGSTOP);
    int n = twice(4);
    _exit(n + twice(5));
  }
  ok(stop(pid) == SIGSTOP, "the child stops");

  struct regs r = {0}, r2;
  ok(regs_get(pid, &r) == sizeof r, "GETREGSET gives 34 words of 8 bytes");
  ok(tag(&r, 0) && tag(&r, 1) && tag(&r, 2) && !tag(&r, 32), "pcc, ra and sp have tags; ddc has none");
  void *here = __builtin_frame_address(0);
  uint32_t d = addr_of(here) - lo(&r, 2);
  ok(d < 4096, "sp is where it should be");

  errno = 0;
  long v = ptrace(PTRACE_PEEKDATA, pid, (void *)(uintptr_t)addr_of(&counter), 0);
  ok(v == 0 && !errno, "PEEKDATA");
  struct user_cap c = {0};
  ok(ptrace(PTRACE_PEEKCAP, pid, (void *)(uintptr_t)addr_of(&text), &c) == 0 && c.tag &&
         !memcmp(&c.val, (void *)&text, 8), "PEEKCAP gives a pointer with its tag");
  uint32_t near = addr_of(&counter) & -8u;
  ok(ptrace(PTRACE_PEEKCAP, pid, (void *)(uintptr_t)near, &c) == 0 && !c.tag, "PEEKCAP of an integer has no tag");

  uint32_t bp = addr_of(twice) & ~1u;
  uint32_t word = ptrace(PTRACE_PEEKDATA, pid, (void *)(uintptr_t)(bp & ~3u), 0);
  uint32_t brk = bp & 2 ? (word & 0xffff) | 0x90020000 : (word & ~0xffffu) | 0x9002;
  ok(ptrace(PTRACE_POKEDATA, pid, (void *)(uintptr_t)(bp & ~3u), (void *)(uintptr_t)brk) == 0, "POKEDATA on code");
  ptrace(PTRACE_CONT, pid, 0, 0);
  ok(stop(pid) == SIGTRAP, "a breakpoint stops it");
  regs_get(pid, &r);
  ok(lo(&r, 0) == bp && tag(&r, 0), "pcc is at the breakpoint");
  ok(lo(&r, 10) == 4, "a0 is the argument");
  siginfo_t si;
  ok(ptrace(PTRACE_GETSIGINFO, pid, 0, &si) == 0 && si.si_code == TRAP_BRKPT && addr_of(si.si_addr) == bp, "GETSIGINFO");
  ptrace(PTRACE_POKEDATA, pid, (void *)(uintptr_t)(bp & ~3u), (void *)(uintptr_t)word);

  ok(regs_set(pid, &r) == 0 && regs_get(pid, &r2) && !memcmp(&r, &r2, sizeof r), "SETREGSET of the same changes nothing");
  r2 = r;
  r2.r[10] = 21;
  r2.tags &= ~(1ull << 10);
  regs_set(pid, &r2);
  regs_get(pid, &r);
  ok(lo(&r, 10) == 21 && tag(&r, 1) && tag(&r, 2), "an integer register");
  r2 = r;
  r2.r[2] -= 16;
  regs_set(pid, &r2);
  regs_get(pid, &r);
  ok(tag(&r, 2) && r.r[2] == r2.r[2], "sp moved, still a capability");
  r.r[2] += 16;
  regs_set(pid, &r);

  // A return address is sealed. To call a function, a debugger has to replace it.
  uint64_t ra = r.r[1], entry = 1ull << 52;
  ok((ra & entry) != 0, "ra is sealed");
  r2 = r;
  r2.r[1] = r.r[0] | entry;
  regs_set(pid, &r2);
  regs_get(pid, &r);
  ok(r.r[1] == r2.r[1] && tag(&r, 1), "ra set to another entry in the program's code");
  r.r[1] = ra;
  regs_set(pid, &r);
  regs_get(pid, &r);
  ok(r.r[1] == ra && tag(&r, 1), "and back");
  r2 = r;
  r2.r[5] = ~0ull >> 12;
  r2.tags |= 1 << 5;
  regs_set(pid, &r2);
  regs_get(pid, &r);
  ok(!tag(&r, 5), "nonsense gets no tag");
  r2.r[5] = 0x3eull << 56;  // R, W, C and LM over all addresses, the kernel's too
  regs_set(pid, &r2);
  regs_get(pid, &r);
  ok(!tag(&r, 5) && r.r[5] == r2.r[5], "nor does a capability to all of memory");
  // A register that lost its capability can get back one that the program has.
  uint64_t sp = r.r[2];
  r2 = r;
  r2.r[2] = 0;
  r2.tags &= ~4ull;
  regs_set(pid, &r2);
  regs_get(pid, &r2);
  r2.r[2] = sp;
  r2.tags |= 4;
  regs_set(pid, &r2);
  regs_get(pid, &r2);
  ok(r2.r[2] == sp && tag(&r2, 2), "sp cleared and put back");

  c = (struct user_cap){sp, 1};
  ok(ptrace(PTRACE_POKECAP, pid, (void *)(uintptr_t)near, &c) == 0 &&
         ptrace(PTRACE_PEEKCAP, pid, (void *)(uintptr_t)near, &c) == 0 && c.tag && c.val == sp,
     "POKECAP puts a capability into memory");
  c = (struct user_cap){sp, 0};
  ptrace(PTRACE_POKECAP, pid, (void *)(uintptr_t)near, &c);
  c = (struct user_cap){sp, 1};
  ptrace(PTRACE_POKECAP, pid, (void *)(uintptr_t)near, &c);
  ptrace(PTRACE_PEEKCAP, pid, (void *)(uintptr_t)near, &c);
  ok(c.tag && c.val == sp, "also over the same bits without a tag");
  c = (struct user_cap){0};
  ptrace(PTRACE_POKECAP, pid, (void *)(uintptr_t)near, &c);

  ptrace(PTRACE_CONT, pid, 0, 0);
  int s;
  waitpid(pid, &s, 0);
  ok(WIFEXITED(s) && WEXITSTATUS(s) == 52, "it goes on, with the new argument");
  if (!anybody() && setuid(1000) == 0) unprivileged();
  printf("ptracetest: %d failed\n", failed);
  return failed != 0;
}
