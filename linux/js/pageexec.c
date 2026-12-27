// /bin/pageexec: runs programs for whoever has the machine in a page or under Node, by
// machine.exec() and machine.spawn(): docs/embedding.md. /init starts it as root, if the page
// offers /page/.exec, and names the user whom programs run as unless they are to run as another.
//
//   /page/.exec/jobs   a line for each new job: its number
//   /page/.exec/job    a command of the page, for messages both ways about one job
//
// Each job has a process of this program, which starts another for the job, and carries what
// that reads and writes. web/jarvis/exec.js is the other end, and says what the messages are.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <poll.h>
#include <pwd.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/signalfd.h>
#include <sys/wait.h>
#include <unistd.h>

#define PAGEIOC_CALL _IO('P', 0) // drivers/misc/jarvis-page.c

// The first byte of a message, to the page and from it.
enum { JOB = 'J', STDOUT = '1', STDERR = '2', EXIT = 'x', FAILED = '!', RUN = 'R', INPUT = '0', NO_INPUT = 'c', KILL = 'k' };

static char buf[32256]; // the most that one message has
static int call;

static void put(const char *p, size_t n) {
  ssize_t w;
  do w = write(call, p, n);
  while (w < 0 && errno == EINTR);
  if (w < 0) _exit(1); // the page is gone, and so is whoever wanted this
}
static ssize_t get(void) {
  ssize_t n;
  do n = read(call, buf, sizeof buf - 1);
  while (n < 0 && errno == EINTR);
  if (n <= 0) _exit(1);
  buf[n] = 0;
  return n;
}
// The page has to have taken the last message before the channel closes.
static _Noreturn void end(size_t n) {
  put(buf, n);
  get();
  _exit(0);
}
static _Noreturn void fail(const char *what, const char *why) {
  buf[0] = FAILED;
  end(1 + snprintf(buf + 1, 1024, "%s: %s", what, why));
}

static char *next(char **at, char *last) {
  char *s = *at;
  if (s > last) return "";
  *at += strlen(s) + 1;
  return s;
}

// In the new process: becomes the program, or says why not on `err`.
static _Noreturn void start(char *at, char *last, const char *usual, int err) {
  static char *none[] = {NULL};
  const char *what = "fork";
  extern char **environ;
  char *user = next(&at, last), *dir = next(&at, last);
  int shell = *next(&at, last) == '1', argc = atoi(next(&at, last));
  char **argv = calloc(argc + 4, sizeof *argv);
  if (!argv) goto no;
  if (!*user) user = (char *)usual;
  what = user;
  errno = 0;
  struct passwd *pw = getpwnam(user);
  if (!pw) {
    if (!errno) errno = EINVAL;
    goto no;
  }
  int n = 0;
  if (shell) {
    argv[n++] = access(pw->pw_shell, X_OK) ? "/bin/sh" : pw->pw_shell;
    argv[n++] = "-c";
  }
  for (int i = 0; i < argc; i++) argv[n++] = next(&at, last);
  if (!n) goto no;

  environ = none;
  setenv("HOME", access(pw->pw_dir, X_OK) ? "/tmp" : pw->pw_dir, 1);
  setenv("USER", user, 1);
  setenv("LOGNAME", user, 1);
  setenv("SHELL", pw->pw_shell, 1);
  setenv("LANG", "C.UTF-8", 1);
  setenv("PATH", "/usr/bin:/usr/sbin:/bin:/sbin:/page/bin", 1);
  setenv("TERM", "dumb", 1);
  while (at <= last) putenv(next(&at, last));

  if (setgid(pw->pw_gid) || initgroups(user, pw->pw_gid) || setuid(pw->pw_uid)) goto no;
  what = *dir ? dir : getenv("HOME");
  if (chdir(what)) goto no;
  sigset_t all;
  sigemptyset(&all);
  sigprocmask(SIG_SETMASK, &all, NULL);
  signal(SIGPIPE, SIG_DFL);
  setsid(); // so that a signal reaches everything that it starts
  what = argv[0];
  execvp(argv[0], argv);
no:
  dprintf(err, "%s: %s", what, strerror(errno));
  _exit(127);
}

// Passes on what a pipe has. Returns 0 at its end, or if there is no more for now.
static int carry(int fd, char type) {
  buf[0] = type;
  ssize_t n;
  do n = read(fd, buf + 1, sizeof buf - 1);
  while (n < 0 && errno == EINTR);
  if (n > 0) put(buf, n + 1);
  return n > 0 ? 1 : n < 0 && errno == EAGAIN ? 0 : -1;
}

static _Noreturn void job(const char *dir, const char *id, const char *usual) {
  char path[256];
  snprintf(path, sizeof path, "%s/job", dir);
  int file = open(path, O_RDONLY | O_CLOEXEC);
  call = file < 0 ? -1 : ioctl(file, PAGEIOC_CALL, 0);
  if (call < 0) _exit(1);
  close(file);
  put(path, (size_t)snprintf(path, sizeof path, "%c%s", JOB, id));
  ssize_t n = get();
  if (buf[0] != RUN) _exit(1);

  int in[2], out[2], err[2], why[2];
  if (pipe2(in, O_CLOEXEC) || pipe2(out, O_CLOEXEC) || pipe2(err, O_CLOEXEC) || pipe2(why, O_CLOEXEC))
    fail("pipe", strerror(errno));
  sigset_t child;
  sigemptyset(&child);
  sigaddset(&child, SIGCHLD);
  signal(SIGCHLD, SIG_DFL);
  sigprocmask(SIG_BLOCK, &child, NULL);
  signal(SIGPIPE, SIG_IGN);
  int ended = signalfd(-1, &child, SFD_CLOEXEC);
  pid_t pid = fork();
  if (pid < 0 || ended < 0) fail("fork", strerror(errno));
  if (!pid) {
    if (dup2(in[0], 0) < 0 || dup2(out[1], 1) < 0 || dup2(err[1], 2) < 0) _exit(127);
    start(buf + 1, buf + n - 1, usual, why[1]);
  }
  close(in[0]), close(out[1]), close(err[1]), close(why[1]);
  ssize_t length = read(why[0], path, sizeof path - 1);
  if (length > 0) {
    path[length] = 0;
    buf[0] = FAILED;
    end(1 + snprintf(buf + 1, sizeof path, "%s", path));
  }
  close(why[0]);
  for (int i = 0; i < 3; i++) fcntl((int[]){in[1], out[0], err[0]}[i], F_SETFL, O_NONBLOCK);

  // The page sends a piece of input for each time that it is asked for one, so that there is
  // never more here than this, and a signal does not have to wait for it.
  static char input[sizeof buf];
  size_t at = 0, have = 0;
  char ask = INPUT;
  put(&ask, 1);
  enum { P_CALL, P_IN, P_OUT, P_ERR, P_END, FDS };
  struct pollfd fds[FDS] = {{call, POLLIN}, {-1, POLLOUT}, {out[0], POLLIN}, {err[0], POLLIN}, {ended, POLLIN}};
  for (;;) {
    if (poll(fds, FDS, -1) < 0) continue;
    if (fds[P_OUT].revents && carry(out[0], STDOUT) < 0) fds[P_OUT].fd = -1;
    if (fds[P_ERR].revents && carry(err[0], STDERR) < 0) fds[P_ERR].fd = -1;
    if (fds[P_IN].revents) {
      ssize_t w = write(in[1], input + at, have - at);
      if (w > 0) at += w;
      if (w < 0 && errno != EAGAIN && errno != EINTR) {
        close(in[1]);
        in[1] = fds[P_IN].fd = -1;
        ask = NO_INPUT;
        put(&ask, 1);
      } else if (at == have) {
        fds[P_IN].fd = -1;
        put(&ask, 1);
      }
    }
    if (fds[P_CALL].revents) {
      n = get();
      if (buf[0] == KILL && n > 1) kill(-pid, buf[1]);
      if (buf[0] == INPUT && in[1] >= 0) {
        at = 0, have = n - 1;
        memcpy(input, buf + 1, have);
        if (have) fds[P_IN].fd = in[1];
        else close(in[1]), in[1] = -1;
      }
    }
    int status;
    if (fds[P_END].revents && waitpid(pid, &status, WNOHANG) == pid) {
      // What it has started may go on and keep these open, so take only what there is.
      if (fds[P_OUT].fd >= 0) while (carry(out[0], STDOUT) > 0);
      if (fds[P_ERR].fd >= 0) while (carry(err[0], STDERR) > 0);
      buf[0] = EXIT;
      buf[1] = WIFSIGNALED(status) ? 1 : 0;
      buf[2] = WIFSIGNALED(status) ? WTERMSIG(status) : WEXITSTATUS(status);
      end(3);
    }
  }
}

int main(int argc, char **argv) {
  if (argc != 3) {
    fputs("usage: pageexec /page/.exec USER\n", stderr);
    return 2;
  }
  char path[256];
  snprintf(path, sizeof path, "%s/jobs", argv[1]);
  int jobs = open(path, O_RDONLY | O_CLOEXEC);
  if (jobs < 0) {
    fprintf(stderr, "pageexec: %s: %s\n", path, strerror(errno));
    return 1;
  }
  signal(SIGCHLD, SIG_IGN);
  for (;;) {
    ssize_t n = read(jobs, buf, sizeof buf - 1);
    if (n < 0 && errno == EINTR) continue;
    if (n <= 0) return 0;
    buf[n] = 0;
    for (char *id = strtok(buf, "\n"); id; id = strtok(NULL, "\n"))
      if (!fork()) job(argv[1], id, argv[2]);
  }
}
