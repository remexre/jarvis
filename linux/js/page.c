// /bin/page: runs a command that the web page around the machine offers. The
// files of commands, under /page, are scripts for it. docs/embedding.md.
//
//   page FILE [ARG]...    or just FILE [ARG]...
//
// The page's function reads this process's input and writes its output, but only
// this end makes the calls: the page sends one message at a time, saying what to
// do. So input that the function does not ask for is left for others to read.
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>

#define PAGEIOC_CALL _IO('P', 0) // drivers/misc/jarvis-page.c

// The first byte of a message. web/jarvis/protocol.js has the same.
enum { RUN = 'R', INPUT = '0', OUTPUT = '1', ERRORS = '2', EXIT = 'x' };

static char buf[32256]; // the most that one message has
static size_t len;

static void add(const char *s) {
  size_t n = strlen(s) + 1;
  if (n > sizeof buf - len) {
    fprintf(stderr, "page: too many arguments, or too large an environment\n");
    _exit(126);
  }
  memcpy(buf + len, s, n);
  len += n;
}

static int put(int fd, const char *p, size_t n) {
  while (n) {
    ssize_t w = write(fd, p, n);
    if (w < 0 && errno == EINTR) continue;
    if (w < 0) return -1;
    p += w;
    n -= w;
  }
  return 0;
}

int main(int argc, char **argv, char **envp) {
  if (argc < 2) {
    fputs("usage: page FILE [ARG]...\n", stderr);
    return 2;
  }
  int file = open(argv[1], O_RDONLY | O_CLOEXEC);
  if (file < 0) {
    fprintf(stderr, "page: %s: %s\n", argv[1], strerror(errno));
    return 127;
  }
  int call = ioctl(file, PAGEIOC_CALL, 0);
  if (call < 0) {
    fprintf(stderr, "page: %s: %s\n", argv[1], errno == ENOTTY ? "not a command of the page" : strerror(errno));
    return 126;
  }
  close(file);

  char cwd[PATH_MAX], count[12];
  buf[len++] = RUN;
  add(getcwd(cwd, sizeof cwd) ? cwd : "");
  snprintf(count, sizeof count, "%d", argc - 1);
  add(count);
  for (int i = 1; i < argc; i++) add(argv[i]);
  for (; *envp; envp++) add(*envp);
  if (put(call, buf, len)) goto lost;

  for (;;) {
    ssize_t n = read(call, buf, sizeof buf);
    if (n < 0 && errno == EINTR) continue;
    if (n < 0) goto lost;
    if (n == 0) {
      errno = ECONNRESET;
      goto lost;
    }
    switch (buf[0]) {
    case OUTPUT:
    case ERRORS:
      if (put(buf[0] - '0', buf + 1, n - 1)) {
        fprintf(stderr, "page: write error: %s\n", strerror(errno));
        return 1;
      }
      break;
    case INPUT:
      do n = read(0, buf + 1, sizeof buf - 1);
      while (n < 0 && errno == EINTR);
      if (n < 0) {
        fprintf(stderr, "page: read error: %s\n", strerror(errno));
        n = 0;
      }
      if (put(call, buf, n + 1)) goto lost; // a message with nothing in it is the end
      break;
    case EXIT:
      return n > 1 ? (unsigned char)buf[1] : 0;
    }
  }
lost:
  fprintf(stderr, "page: %s: %s\n", argv[1], strerror(errno));
  return 1;
}
