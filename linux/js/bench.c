// jsbench.js for an ordinary process.
#define _GNU_SOURCE
#include <fcntl.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec * 1e6 + t.tv_nsec / 1e3;
}
#define TIME(what, count, op) do { \
    int n_ = (count); \
    double t_ = now(); \
    for (int i = 0; i < n_; i++) { op; } \
    printf("%-28s %9.1f us\n", what, (now() - t_) / n_); \
  } while (0)
static void run(char *path, char **argv) {
  extern char **environ;
  pid_t p;
  int s;
  if (posix_spawn(&p, path, 0, 0, argv, environ) || waitpid(p, &s, 0) < 0) exit(1);
}

static char big[60 << 10];
int main(int argc, char **argv) {
  int n = argc > 1 ? atoi(argv[1]) : 2000;
  TIME("getppid()", n, syscall(SYS_getppid));
  int fd = open("/dev/zero", O_RDONLY), out = open("/dev/null", O_WRONLY);
  TIME("read() of 64 bytes", n, if (read(fd, big, 64) != 64) return 1);
  TIME("read() of 60 KiB", n / 4, if (read(fd, big, sizeof big) != sizeof big) return 1);
  TIME("write() of 60 KiB", n / 4, if (write(out, big, sizeof big) != sizeof big) return 1);
  TIME("spawn() and wait(), true", n / 40, run("/bin/true", (char *[]){"true", 0}));
  TIME("the same of js", n / 80, run("/bin/js", (char *[]){"js", "-e", "", 0}));
}
