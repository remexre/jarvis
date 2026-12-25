// Makes the same random system calls as replay.js and prints what came back, to
// compare a JavaScript process with an ordinary one:
//   replay SEED COUNT      in an empty directory
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <unistd.h>

static uint32_t state;
static uint32_t rnd(uint32_t n) {
  state ^= state << 13;
  state ^= state >> 17;
  state ^= state << 5;
  return (state >> 3) % n;
}
// Mostly a descriptor that is likely open, and never one of the first three.
static int rfd(void) {
  if (rnd(12)) return 3 + rnd(9);
  int fd = (int)rnd(60) - 5;
  return fd >= 0 && fd < 3 ? 40 : fd;
}
static const char *name(void) {
  static const char *names[] = {"a", "b", "d", "d/x", "d/y", "e", "e/z", "no/such", "a/b", ""};
  return names[rnd(10)];
}
static uint32_t hash(const unsigned char *p, long n) {
  uint32_t h = 2166136261u;
  for (long i = 0; i < n; i++) h = (h ^ p[i]) * 16777619u;
  return h;
}
static long long err(long long r) { return r < 0 ? -errno : r; }
static int by_name(const void *a, const void *b) { return strcmp(a, b); }

static unsigned char buf[80000];
int main(int argc, char **argv) {
  if (argc != 3) return 2;
  signal(SIGPIPE, SIG_IGN);
  state = atoi(argv[1]) * 2654435761u + 1;
  int count = atoi(argv[2]);
  static const int flags[] = {O_RDONLY, O_WRONLY, O_RDWR, O_RDWR | O_CREAT, O_WRONLY | O_CREAT | O_TRUNC,
                              O_RDWR | O_CREAT | O_EXCL, O_WRONLY | O_APPEND | O_CREAT, O_RDONLY | O_DIRECTORY};
  for (int i = 0; i < count; i++) {
    int op = rnd(20), fd, n;
    long long r;
    printf("%d %d: ", i, op);
    switch (op) {
    case 0: case 1: case 2: {
      const char *s = name();
      int f = flags[rnd(8)];
      printf("open %s %o = %lld", s, f, err(open(s, f, 0600 | rnd(64))));
      break;
    }
    case 3:
      fd = rfd();
      printf("close %d = %lld", fd, err(close(fd)));
      break;
    case 4: case 5: case 6: {
      fd = rfd(), n = rnd(4) ? rnd(300) : rnd(61000);
      memset(buf, 0, n);
      r = err(read(fd, buf, n));
      printf("read %d %d = %lld %08x", fd, n, r, hash(buf, r > 0 ? r : 0));
      break;
    }
    case 7: case 8: case 9: {
      fd = rfd(), n = rnd(4) ? rnd(300) : rnd(61000);
      uint32_t s = rnd(1 << 20);
      for (int k = 0; k < n; k++) buf[k] = (s + k * 7) >> 2;
      printf("write %d %d = %lld", fd, n, err(write(fd, buf, n)));
      break;
    }
    case 10: {
      fd = rfd(), n = rnd(2000);
      long long at = (long long)rnd(100000) * (rnd(8) ? 1 : 100000);
      r = err(pread(fd, buf, n, at));
      printf("pread %d %d %lld = %lld %08x", fd, n, at, r, hash(buf, r > 0 ? r : 0));
      break;
    }
    case 11: {
      fd = rfd(), n = rnd(2000);
      long long at = (long long)rnd(100000) * (rnd(8) ? 1 : 100000);
      memset(buf, 'p', n);
      printf("pwrite %d %d %lld = %lld", fd, n, at, 
             // musl's pwrite() works around O_APPEND, which the kernel's obeys.
             err(syscall(SYS_pwrite64, fd, buf, n, (long)at, (long)(at >> 32))));
      break;
    }
    case 12: {
      fd = rfd();
      long long at = (long long)rnd(100000) - 1000;
      int whence = rnd(4);
      printf("lseek %d %lld %d = %lld", fd, at, whence, err(lseek(fd, at, whence)));
      break;
    }
    case 13:
      fd = rfd(), n = rfd();
      if (n > 40) n = 40;
      if (fd == n) printf("same");
      else printf("dup3 %d %d = %lld", fd, n, err(dup3(fd, n, 0)));
      break;
    case 14: {
      int p[2] = {-1, -1};
      r = err(pipe2(p, O_NONBLOCK));
      printf("pipe = %lld %d %d", r, p[0], p[1]);
      break;
    }
    case 15: {
      fd = rfd();
      long long size = rnd(90000);
      printf("ftruncate %d %lld = %lld", fd, size, err(ftruncate(fd, size)));
      break;
    }
    case 16: {
      struct stat st = {0};
      if (rnd(2)) {
        const char *s = name();
        r = err(stat(s, &st));
        printf("stat %s = %lld", s, r);
      } else {
        fd = rfd();
        r = err(fstat(fd, &st));
        printf("fstat %d = %lld", fd, r);
      }
      if (r == 0) printf(" %o %d %lld", st.st_mode, (int)st.st_nlink, S_ISREG(st.st_mode) ? (long long)st.st_size : 0);
      break;
    }
    case 17: {
      const char *s = name(), *t = name();
      printf("rename %s %s = %lld", s, t, err(rename(s, t)));
      break;
    }
    case 18: {
      const char *s = name();
      if (rnd(3)) printf("mkdir %s = %lld", s, err(mkdir(s, 0755)));
      else if (rnd(2)) printf("unlink %s = %lld", s, err(unlink(s)));
      else printf("rmdir %s = %lld", s, err(rmdir(s)));
      break;
    }
    case 19: {
      static char names[64][32];
      int k = 0;
      DIR *d = opendir(".");
      if (!d) { printf("ls = %d", -errno); break; }
      for (struct dirent *e; (e = readdir(d));)
        if (strcmp(e->d_name, ".") && strcmp(e->d_name, "..")) snprintf(names[k++], 32, "%s%s", e->d_name, e->d_type == DT_DIR ? "/" : "");
      closedir(d);
      qsort(names, k, 32, by_name);
      printf("ls =");
      for (int j = 0; j < k; j++) printf(" %s", names[j]);
      break;
    }
    }
    printf("\n");
  }
  return 0;
}
