// Random reads and writes of one file, by several descriptors opened at different
// times, a mapping, and two processes, each compared with what it should give:
//   filetest SEED COUNT FILE
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

enum { MAX = 200000, FDS = 5 };
static uint32_t state;
static uint32_t rnd(uint32_t n) {
  state ^= state << 13;
  state ^= state >> 17;
  state ^= state << 5;
  return (state >> 3) % n;
}
static const char *file;
static int step;
static void fail(const char *what, long got, long want) {
  printf("filetest: step %d: %s: got %ld, want %ld, errno %d\n", step, what, got, want, errno);
  exit(1);
}

// What the file should hold. Shared with children.
static struct { int size; unsigned char data[MAX]; } *want;
static unsigned char buf[MAX];

static void compare(const char *what, const unsigned char *got, int at, int n) {
  for (int i = 0; i < n; i++)
    if (got[i] != want->data[at + i]) {
      printf("filetest: %s of %d at %d differs first at %d\n", what, n, at, at + i);
      fail(what, got[i], want->data[at + i]);
    }
}
static void put(int fd, int at, int n, int append) {
  for (int i = 0; i < n; i++) buf[i] = rnd(255) + 1;
  if (append) at = want->size;
  long r = append ? write(fd, buf, n) : pwrite(fd, buf, n, at);
  if (r != n) fail(append ? "append" : "pwrite", r, n);
  if (at > want->size) memset(want->data + want->size, 0, at - want->size);
  memcpy(want->data + at, buf, n);
  if (at + n > want->size) want->size = at + n;
}

int main(int argc, char **argv) {
  if (argc != 4) return 2;
  state = atoi(argv[1]) * 2654435761u + 1;
  file = argv[3];
  want = mmap(0, sizeof *want, PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0);
  int fds[FDS], append[FDS];
  close(open(file, O_RDWR | O_CREAT | O_TRUNC, 0644));
  for (int i = 0; i < FDS; i++) fds[i] = open(file, O_RDWR), append[i] = 0;
  for (step = 0; step < atoi(argv[2]); step++) {
    int k = rnd(FDS), fd = fds[k], n = rnd(3) ? rnd(3000) : rnd(40000), at = rnd(MAX - 40000);
    struct stat st;
    // Now and then a child does it, with a descriptor of its own.
    pid_t pid = rnd(20) ? -1 : fork();
    if (pid > 0) {
      int status;
      waitpid(pid, &status, 0);
      if (status) return 1;
      rnd(7); // go on differently from the child
      continue;
    }
    if (pid == 0) fd = open(file, O_RDWR | (append[k] ? O_APPEND : 0));
    switch (rnd(8)) {
    case 0: case 1:
      if (append[k]) at = want->size;
      if (at + n <= MAX) put(fd, at, n, append[k]);
      break;
    case 2: case 3: case 4: {
      if (fstat(fd, &st) || st.st_size != want->size) fail("fstat", st.st_size, want->size);
      long r = pread(fd, buf, n, at), full = want->size - at;
      full = full < 0 ? 0 : full < n ? full : n;
      if (r != full) fail("pread", r, full);
      compare("pread", buf, at, r);
      break;
    }
    case 5: {
      if (!want->size) break;
      unsigned char *p = mmap(0, want->size, PROT_READ, MAP_PRIVATE, fd, 0);
      if (p == MAP_FAILED) fail("mmap", -1, 0);
      compare("mapping", p, 0, want->size);
      munmap(p, want->size);
      break;
    }
    case 6:
      if (rnd(3)) break;
      n = rnd(4) ? rnd(want->size + 1) : rnd(MAX);
      if (ftruncate(fd, n)) fail("ftruncate", -1, 0);
      if (n > want->size) memset(want->data + want->size, 0, n - want->size);
      want->size = n;
      break;
    case 7:
      if (pid == 0) break;
      close(fd);
      append[k] = !rnd(4);
      fds[k] = open(file, O_RDWR | (append[k] ? O_APPEND : 0));
      if (fds[k] < 0) fail("open", -1, 0);
    }
    if (pid == 0) _exit(0);
  }
  printf("filetest: seed %s passed\n", argv[1]);
  return 0;
}
