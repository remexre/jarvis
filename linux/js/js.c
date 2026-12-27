// /bin/js: the half of a JavaScript process that Linux sees. The program runs in
// a web worker outside the machine. This stub makes its system calls and holds
// its capabilities, and is what the kernel gives a pid, file descriptors and
// signals to. docs/js-processes.md describes how it all works.
//
//   js FILE [ARG]...      or make FILE executable, starting with #!/bin/js
//   js -e SOURCE [ARG]...
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <spawn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <ucontext.h>
#include <unistd.h>

// drivers/misc/jarvis-js.c
#define JSIOC_RING _IO('J', 0)
#define JSIOC_RING_WAIT _IO('J', 1)
enum { RING_REPLY = 1, RING_SIGNAL = 2 };

// web/jarvis/protocol.js has the same layout.
enum { WINDOW = 64 << 10, HEADER = 1024 };
enum op { SYSCALL, HELLO, POLL, SPAWN, SIGACTION, NARROW, DROP, LOAD, STORE, READ, WRITE, CRASH };
enum { RETURNS_CAP = 1, CLIP = 2, TABLE_OUT = 4 };
enum kind { INT, DATA, TABLE, HANDLE };
struct arg {
  uint32_t kind, a, b, c;
};
struct fix {
  uint32_t at;
  struct arg p;
};
struct header {
  uint32_t state, signal, op, nr, flags;
  uint32_t in_off, in_len, out_off, out_len;
  uint32_t table_off, table_len, fix_off, fix_count;
  int32_t ret;
  uint32_t pending[2];
  struct arg args[6];
  struct {
    uint32_t handle, addr, base, len, perms, flags;
  } cap;
};
// What a request returns if a signal came before it started. The runtime runs the
// handlers and then asks again, whatever the request was.
#define ENOTSTARTED 512
#define WHOLE UINT32_MAX

static int chan;                          // /dev/js
static char *win;                         // the window
#define H ((volatile struct header *)win)
static _Alignas(16) char table[32 << 10]; // blocks that hold pointers: argv, iovec...

static void die(const char *what) {
  perror(what);
  _exit(126);
}

// --- capabilities ---------------------------------------------------------

// The capabilities of the program. JavaScript names one by a handle, which is a
// slot number and how often the slot has been used, so a stale one finds nothing.
enum { SLOTS = 1024 };
static struct {
  void *cap;
  uint16_t uses, live;
} slots[SLOTS];

static uint32_t keep(void *p) {
  static unsigned next;
  for (unsigned i = 0; i < SLOTS; i++) {
    unsigned s = (next + i) % SLOTS;
    if (slots[s].live) continue;
    next = s + 1;
    slots[s].cap = p;
    slots[s].live = 1;
    if (!++slots[s].uses) slots[s].uses = 1;
    return (uint32_t)slots[s].uses << 16 | s;
  }
  return 0;
}
static void **find(uint32_t handle) {
  unsigned s = handle & 0xffff;
  if (s >= SLOTS || !slots[s].live || slots[s].uses != handle >> 16) return 0;
  return &slots[s].cap;
}
static uint32_t addr(void *p) { return __builtin_cheri_address_get(p); }

// Keeps a capability and describes it in the reply.
static int32_t give(void *p) {
  uint32_t h = keep(p);
  if (!h) return -EMFILE;
  H->cap.handle = h;
  H->cap.addr = addr(p);
  H->cap.base = __builtin_cheri_base_get(p);
  H->cap.len = __builtin_cheri_length_get(p);
  H->cap.perms = __builtin_cheri_perms_get(p);
  H->cap.flags = __builtin_cheri_tag_get(p) | __builtin_cheri_sealed_get(p) << 1;
  return 0;
}

// An argument, as the register that the kernel should see. Whatever is wrong with
// a pointer ends in an untagged one, which the kernel refuses.
static int decode(const struct arg *a, uintptr_t *out) {
  char *base;
  uint32_t off = a->a, len = a->b;
  switch (a->kind) {
  case INT:
    *out = (uintptr_t)a->a;
    return 0;
  case DATA:
  case TABLE:
    base = a->kind == DATA ? win : table;
    uint32_t size = a->kind == DATA ? WINDOW : sizeof table;
    if (off > size || len > size - off) return -EINVAL;
    break;
  case HANDLE: {
    void **p = find(a->a);
    if (!p) return -EBADF;
    base = *p;
    off = a->b;
    len = a->c;
    if (len == WHOLE) {
      *out = (uintptr_t)(base + off);
      return 0;
    }
    break;
  }
  default:
    return -EINVAL;
  }
  *out = (uintptr_t)__builtin_cheri_bounds_set(base + off, len);
  return 0;
}

// Builds a block with pointers in it. The window cannot hold tags, so the block
// goes to private memory, and then the pointers go in.
static int build_table(const struct header *h) {
  uint32_t off = h->table_off, len = h->table_len;
  if (off > WINDOW || len > WINDOW - off || len > sizeof table) return -EINVAL;
  if (h->fix_off > WINDOW || h->fix_off % 4 || h->fix_count > (WINDOW - h->fix_off) / sizeof(struct fix))
    return -EINVAL;
  memcpy(table, win + off, len);
  const struct fix *f = (const struct fix *)(win + h->fix_off);
  for (uint32_t i = 0; i < h->fix_count; i++) {
    uintptr_t v;
    struct arg a = f[i].p;
    if (f[i].at % sizeof v || f[i].at >= len || sizeof v > len - f[i].at) return -EINVAL;
    int r = decode(&a, &v);
    if (r) return r;
    *(uintptr_t *)(table + f[i].at) = v;
  }
  return 0;
}

// --- signals --------------------------------------------------------------

static volatile uint32_t pending[2]; // signals caught and not yet reported
static volatile sig_atomic_t probe_failed;

// guarded_syscall(regs) makes a system call, unless a signal is pending: then it
// returns -ENOTSTARTED. A handler that interrupts it before the ecall sends it to
// that exit too, so no signal can slip in between and leave the call to block.
// probe_load(p) and probe_store(p, v) touch memory that may not be there.
uintptr_t guarded_syscall(const uintptr_t regs[7], const volatile uint32_t pending[2]);
void *probe_load(void **p);
void probe_store(void **p, void *v);
extern char guard_begin[], guard_end[], guard_cancel[], probe_begin[], probe_end[];
__asm__(
    ".text\n .p2align 2\n"
    ".globl guarded_syscall, guard_begin, guard_end, guard_cancel\n"
    ".type guarded_syscall, @function\n"
    "guarded_syscall:\n"
    "guard_begin:\n"
    "  lw t0, 0(a1)\n"
    "  lw t1, 4(a1)\n"
    "  or t0, t0, t1\n"
    "  bnez t0, guard_cancel\n"
    "  ymv t0, a0\n"
    "  ly a7, 0(t0)\n"
    "  ly a0, 8(t0)\n"
    "  ly a1, 16(t0)\n"
    "  ly a2, 24(t0)\n"
    "  ly a3, 32(t0)\n"
    "  ly a4, 40(t0)\n"
    "  ly a5, 48(t0)\n"
    "  ecall\n"
    "guard_end:\n"
    "  ret\n"
    "guard_cancel:\n"
    "  li a0, -512\n"
    "  ret\n"
    ".size guarded_syscall, . - guarded_syscall\n"
    ".globl probe_load, probe_store, probe_begin, probe_end\n"
    ".type probe_load, @function\n .type probe_store, @function\n"
    "probe_begin:\n"
    "probe_load:\n"
    "  ly a0, 0(a0)\n"
    "  ret\n"
    ".size probe_load, . - probe_load\n"
    "probe_store:\n"
    "  sy a1, 0(a0)\n"
    "probe_end:\n"
    "  ret\n"
    ".size probe_store, . - probe_store\n");

static void on_signal(int sig, siginfo_t *si, void *ctx) {
  (void)si;
  greg_t *pc = &((ucontext_t *)ctx)->uc_mcontext.__gregs[REG_PC];
  uint32_t at = addr((void *)*pc);
  int saved = errno;
  __atomic_fetch_or(&pending[(sig - 1) / 32], 1u << (sig - 1) % 32, __ATOMIC_RELAXED);
  if (at >= addr(guard_begin) && at < addr(guard_end))
    *pc = (greg_t)__builtin_cheri_address_set((void *)*pc, addr(guard_cancel));
  else
    ioctl(chan, JSIOC_RING, RING_SIGNAL); // tell a program that is busy
  errno = saved;
}
static void on_probe(int sig, siginfo_t *si, void *ctx) {
  (void)si;
  greg_t *pc = &((ucontext_t *)ctx)->uc_mcontext.__gregs[REG_PC];
  uint32_t at = addr((void *)*pc);
  if (at < addr(probe_begin) || at >= addr(probe_end)) {
    // Not ours. Let it happen again and end the process.
    signal(sig, SIG_DFL);
    return;
  }
  probe_failed = 1;
  *pc = (greg_t)__builtin_cheri_address_set((void *)*pc, addr(probe_end)); // the cret
}

enum { DEFAULT, IGNORE, CATCH };
static int set_signal(int sig, unsigned how) {
  struct sigaction sa = {0};
  if (how > CATCH) return -EINVAL;
  if (how == CATCH) {
    sa.sa_sigaction = on_signal;
    sa.sa_flags = SA_SIGINFO; // never SA_RESTART: the runtime decides
    sigfillset(&sa.sa_mask);
  } else sa.sa_handler = how == IGNORE ? SIG_IGN : SIG_DFL;
  return sigaction(sig, &sa, 0) ? -errno : 0;
}

// A load or store of a pointer through a capability of the program's.
static int probe(void **p, void **v, int store) {
  struct sigaction sa = {.sa_sigaction = on_probe, .sa_flags = SA_SIGINFO}, segv, bus;
  if (addr(p) % sizeof *p) return -EINVAL;
  probe_failed = 0;
  sigaction(SIGSEGV, &sa, &segv);
  sigaction(SIGBUS, &sa, &bus);
  if (store) probe_store(p, *v);
  else *v = probe_load(p);
  sigaction(SIGSEGV, &segv, 0);
  sigaction(SIGBUS, &bus, 0);
  return probe_failed ? -EFAULT : 0;
}

// --- requests -------------------------------------------------------------

// What the child does to its file descriptors before it runs the program.
struct action {
  int32_t what, fd, from; // DUP: from -> fd. CLOSE: fd.
};
enum { DUP, CLOSE };
// args: path, argv, envp, actions, how many, process group or -1.
static int spawn(const uintptr_t *a) {
  const struct action *act = (const struct action *)a[3];
  uint32_t n = a[4];
  int pgroup = a[5], r = 0;
  pid_t pid;
  posix_spawn_file_actions_t fa;
  posix_spawnattr_t attr;
  if (n > WINDOW / sizeof *act) return -EINVAL;
  posix_spawn_file_actions_init(&fa);
  posix_spawnattr_init(&attr);
  for (uint32_t i = 0; i < n && !r; i++) {
    struct action one = act[i];
    if (one.what == DUP) r = posix_spawn_file_actions_adddup2(&fa, one.from, one.fd);
    else if (one.what == CLOSE) r = posix_spawn_file_actions_addclose(&fa, one.fd);
    else r = EINVAL;
  }
  if (pgroup >= 0 && !r) {
    posix_spawnattr_setflags(&attr, POSIX_SPAWN_SETPGROUP);
    posix_spawnattr_setpgroup(&attr, pgroup);
  }
  if (!r) r = posix_spawn(&pid, (char *)a[0], &fa, &attr, (char **)a[1], (char **)a[2]);
  posix_spawn_file_actions_destroy(&fa);
  posix_spawnattr_destroy(&attr);
  return r ? -r : pid;
}

static int32_t serve(const struct header *h) {
  uintptr_t a[7];
  int r;
  if (h->table_len && (r = build_table(h))) return r;
  for (int i = 0; i < 6; i++)
    if ((r = decode(&h->args[i], &a[i + 1]))) return r;
  uint32_t handle = h->args[0].a;
  void **slot = h->op >= NARROW && h->op <= WRITE ? find(handle) : 0;
  if (h->op >= NARROW && h->op <= WRITE && !slot) return -EBADF;

  switch ((enum op)h->op) {
  case SYSCALL: {
    // These would leave two processes sharing one worker, or none.
    if (h->nr == SYS_clone || h->nr == SYS_clone3 || h->nr == SYS_rt_sigreturn) return -ENOSYS;
    a[0] = h->nr;
    uintptr_t v = guarded_syscall(a, pending);
    if (h->flags & RETURNS_CAP && __builtin_cheri_tag_get((void *)v)) return give((void *)v);
    if (h->flags & TABLE_OUT && (int32_t)v >= 0) memcpy(win + h->table_off, table, h->table_len);
    return (int32_t)v;
  }
  case POLL:
    return 0;
  case SPAWN:
    return spawn(a + 1);
  case SIGACTION:
    return set_signal(h->args[0].a, h->args[1].a);
  // Handles: the first argument is the handle, then an offset.
  case NARROW: { // length or -1, permissions to keep
    char *p = (char *)*slot + (uint32_t)a[2];
    if ((uint32_t)a[3] != WHOLE) p = __builtin_cheri_bounds_set(p, (uint32_t)a[3]);
    return give(__builtin_cheri_perms_and(p, (uint32_t)a[4]));
  }
  case DROP:
    *slot = 0;
    slots[handle & 0xffff].live = 0;
    return 0;
  case LOAD: {
    void *v;
    r = probe((void **)((char *)*slot + (uint32_t)a[2]), &v, 0);
    return r ? r : give(v);
  }
  case STORE: { // another handle, or an integer
    void *v = (void *)a[3];
    return probe((void **)((char *)*slot + (uint32_t)a[2]), &v, 1);
  }
  // The kernel does the copying, so a bad pointer is EFAULT here as anywhere.
  case READ: // memory in the window, length
    r = pwrite(chan, (char *)*slot + (uint32_t)a[2], (uint32_t)a[4], h->args[2].a);
    return r < 0 ? -errno : r;
  case WRITE:
    r = pread(chan, (char *)*slot + (uint32_t)a[2], (uint32_t)a[4], h->args[2].a);
    return r < 0 ? -errno : r;
  default:
    return -EINVAL;
  }
}

static size_t put_strings(char *to, char **v) {
  size_t n = 0;
  for (; *v; v++) {
    size_t len = strlen(*v) + 1;
    if (len > WINDOW - HEADER - n) {
      errno = E2BIG;
      die("js");
    }
    memcpy(to + n, *v, len);
    n += len;
  }
  return n;
}

int main(int argc, char **argv, char **envp) {
  if (argc < 2) {
    fputs("usage: js FILE [ARG]... | js -e SOURCE [ARG]...\n", stderr);
    return 2;
  }
  int fd = open("/dev/js", O_RDWR | O_CLOEXEC);
  if (fd < 0) die(errno == EAGAIN ? "js: too many JavaScript processes" : "js: this machine cannot run JavaScript: /dev/js");
  // Out of the way of the program's descriptors, which start where they should.
  chan = fcntl(fd, F_DUPFD_CLOEXEC, 1000);
  if (chan < 0) chan = fcntl(fd, F_DUPFD_CLOEXEC, 100);
  if (chan < 0) die("js: /dev/js");
  close(fd);
  win = mmap(0, WINDOW, PROT_READ | PROT_WRITE, MAP_SHARED, chan, 0);
  if (win == MAP_FAILED) die("js: mmap");

  // The greeting: arguments and environment.
  H->op = HELLO;
  H->args[0].a = argc - 1;
  size_t n = put_strings(win + HEADER, argv + 1);
  H->out_off = HEADER;
  H->out_len = n + put_strings(win + HEADER + n, envp);

  for (int ring = RING_REPLY;;) {
    // A signal does not end the wait, but the host must not hear twice.
    while (ioctl(chan, JSIOC_RING_WAIT, ring) < 0) {
      if (errno != EINTR) die("js: ioctl");
      ring = 0;
    }
    ring = RING_REPLY;
    struct header h;
    memcpy(&h, win, sizeof h); // the host leaves the window alone now
    if (h.op == CRASH) {
      if (h.in_len > WINDOW - HEADER) h.in_len = 0;
      dprintf(2, "js: the worker failed: %.*s\n", (int)h.in_len, win + HEADER);
      signal(SIGABRT, SIG_DFL);
      raise(SIGABRT);
      _exit(134);
    }
    int32_t ret = serve(&h);
    H->ret = ret;
    if (h.flags & CLIP) H->out_len = ret < 0 ? 0 : (uint32_t)ret < h.out_len ? (uint32_t)ret : h.out_len;
    // A DROP may come from garbage collection, where no handler should run. The next
    // request reports the signals.
    for (int i = 0; i < 2; i++)
      H->pending[i] = pending[i] && h.op != DROP ? __atomic_exchange_n(&pending[i], 0, __ATOMIC_RELAXED) : 0;
  }
}
