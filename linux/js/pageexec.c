// /bin/pageexec: runs programs for whoever has the machine in a page or under Node, by
// machine.exec(), machine.spawn() and machine.openTerminal(): docs/embedding.md. /init starts it
// as root, if the page offers /page/.exec, and names the user whom programs run as unless they are
// to run as another.
//
//   /page/.exec/jobs   a line for each new job: its number
//   /page/.exec/job    a command of the page, for messages both ways about one job
//
// Each job has a process of this program, which starts another for the job, and carries what
// that reads and writes, by pipes or by a terminal of its own. web/jarvis/exec.js is the other end,
// and says what the messages are.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <poll.h>
#include <pty.h>
#include <pwd.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/signalfd.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

#define PAGEIOC_CALL _IO('P', 0) // drivers/misc/jarvis-page.c

// The first byte of a message, to the page and from it.
enum {
  JOB = 'J', STDOUT = '1', STDERR = '2', EXIT = 'x', FAILED = '!', RUN = 'R', INPUT = '0', NO_INPUT = 'c',
  KILL = 'k', SIZE = 'z', HANG_UP = 'h', SHOWN = 's',
};

// How much a terminal's program may write that the page has not shown yet. Then it has to wait, as
// for any slow terminal, and ^C does not come after all that was still to be shown.
#define AHEAD (128 << 10)
// What may be left of a program's output when it has ended: more than any pipe or terminal holds.
#define LEFT (256 << 10)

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

// "COLUMNS ROWS"
static struct winsize size_of(const char *s) {
  struct winsize size = {0};
  sscanf(s, "%hu %hu", &size.ws_col, &size.ws_row);
  return size;
}

// In the new process: becomes the program, or says why not on `err`. `tty` is its terminal, or -1.
static _Noreturn void start(char *at, char *last, const char *usual, int tty, int err) {
  static char *none[] = {NULL};
  const char *what = "fork";
  extern char **environ;
  char login[64];
  // What /init says of the page's terminals.
  const char *term = getenv("TERM"), *color = getenv("COLORTERM");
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
  // With nothing to run, a login shell, whose name starts with a dash.
  const char *program = argv[0];
  if (!n) {
    program = access(pw->pw_shell, X_OK) ? "/bin/sh" : pw->pw_shell;
    snprintf(login, sizeof login, "-%s", strrchr(program, '/') ? strrchr(program, '/') + 1 : program);
    argv[0] = login;
  }

  environ = none;
  setenv("HOME", access(pw->pw_dir, X_OK) ? "/tmp" : pw->pw_dir, 1);
  setenv("USER", user, 1);
  setenv("LOGNAME", user, 1);
  setenv("SHELL", pw->pw_shell, 1);
  setenv("LANG", "C.UTF-8", 1);
  setenv("PATH", "/usr/bin:/usr/sbin:/bin:/sbin:/page/bin", 1);
  setenv("TERM", tty >= 0 && term ? term : "dumb", 1);
  if (tty >= 0 && color) setenv("COLORTERM", color, 1);
  while (at <= last) putenv(next(&at, last));

  setsid(); // so that a signal reaches everything that it starts
  if (tty >= 0) {
    what = "terminal";
    if (ioctl(tty, TIOCSCTTY, 0) || fchown(tty, pw->pw_uid, -1) || (tty > 2 && close(tty))) goto no;
    what = user;
  }
  if (setgid(pw->pw_gid) || initgroups(user, pw->pw_gid) || setuid(pw->pw_uid)) goto no;
  what = *dir ? dir : getenv("HOME");
  if (chdir(what)) goto no;
  sigset_t all;
  sigemptyset(&all);
  sigprocmask(SIG_SETMASK, &all, NULL);
  // /init's shell has what it starts in the background ignore ^C.
  for (int i = 1; i < NSIG; i++) signal(i, SIG_DFL);
  what = program;
  execvp(program, argv);
no:
  dprintf(err, "%s: %s", what, strerror(errno));
  _exit(127);
}

// Passes on what a pipe or terminal has, and returns how much that was: 0 if there is no more for
// now, and -1 at its end.
static ssize_t carry(int fd, char type) {
  buf[0] = type;
  ssize_t n;
  do n = read(fd, buf + 1, sizeof buf - 1);
  while (n < 0 && errno == EINTR);
  if (n > 0) put(buf, n + 1);
  return n > 0 ? n : n < 0 && errno == EAGAIN ? 0 : -1;
}

// The same for all that a program has left. What it has started may go on, so there is a limit.
static void carry_rest(int fd, char type) {
  ssize_t n;
  for (ssize_t left = LEFT; left > 0 && (n = carry(fd, type)) > 0; left -= n);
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

  // The program's ends of its input, output and errors, and ours. A terminal is all three, and we
  // have one end of it.
  int its[3] = {-1, -1, -1}, in = -1, out = -1, err = -1, terminal = -1, why[2];
  char *at_size = buf + 1, *last = buf + n - 1, *size = next(&at_size, last);
  if (*size) {
    struct winsize ws = size_of(size);
    struct termios t;
    if (openpty(&terminal, &its[0], NULL, NULL, &ws)) fail("terminal", strerror(errno));
    // So that backspace takes away all of a character, in what reads lines without an editor.
    if (!tcgetattr(its[0], &t)) t.c_iflag |= IUTF8, tcsetattr(its[0], TCSANOW, &t);
    fcntl(terminal, F_SETFD, FD_CLOEXEC);
    its[1] = its[2] = its[0], in = out = terminal;
  } else {
    int p[3][2];
    for (int i = 0; i < 3; i++)
      if (pipe2(p[i], O_CLOEXEC)) fail("pipe", strerror(errno));
    its[0] = p[0][0], its[1] = p[1][1], its[2] = p[2][1];
    in = p[0][1], out = p[1][0], err = p[2][0];
  }
  if (pipe2(why, O_CLOEXEC)) fail("pipe", strerror(errno));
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
    for (int i = 0; i < 3; i++)
      if (dup2(its[i], i) < 0) _exit(127);
    start(at_size, last, usual, terminal < 0 ? -1 : its[0], why[1]);
  }
  for (int i = 0; i < (terminal < 0 ? 3 : 1); i++) close(its[i]);
  close(why[1]);
  ssize_t length = read(why[0], path, sizeof path - 1);
  if (length > 0) {
    path[length] = 0;
    buf[0] = FAILED;
    end(1 + snprintf(buf + 1, sizeof path, "%s", path));
  }
  close(why[0]);
  fcntl(in, F_SETFL, O_NONBLOCK);
  fcntl(out, F_SETFL, O_NONBLOCK);
  if (err >= 0) fcntl(err, F_SETFL, O_NONBLOCK);

  // The page sends a piece of input for each time that it is asked for one, so that there is
  // never more here than this, and a signal does not have to wait for it. The first time also
  // says that the program has started.
  static char input[sizeof buf];
  size_t at = 0, have = 0;
  ssize_t shown = 0; // less than what was sent, by what the page has not shown
  char ask = INPUT;
  put(&ask, 1);
  enum { P_CALL, P_IN, P_OUT, P_ERR, P_END, FDS };
  struct pollfd fds[FDS] = {{call, POLLIN}, {-1, POLLOUT}, {out, POLLIN}, {err, POLLIN}, {ended, POLLIN}};
  for (;;) {
    if (poll(fds, FDS, -1) < 0) continue;
    if (fds[P_OUT].revents) {
      ssize_t w = carry(out, STDOUT);
      if (w < 0) out = -1;
      else if (terminal >= 0) shown -= w;
    }
    if (fds[P_ERR].revents && carry(err, STDERR) < 0) fds[P_ERR].fd = -1;
    if (fds[P_IN].revents) {
      ssize_t w = write(in, input + at, have - at);
      if (w > 0) at += w;
      if (w < 0 && errno != EAGAIN && errno != EINTR) {
        if (terminal < 0) close(in);
        in = fds[P_IN].fd = -1;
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
      if (buf[0] == INPUT && in >= 0) {
        at = 0, have = n - 1;
        memcpy(input, buf + 1, have);
        if (have) fds[P_IN].fd = in;
        else close(in), in = -1;
      }
      if (buf[0] == SHOWN) shown += atoi(buf + 1);
      if (buf[0] == SIZE && terminal >= 0) {
        // The kernel tells the program, with SIGWINCH.
        struct winsize ws = size_of(buf + 1);
        ioctl(terminal, TIOCSWINSZ, &ws);
      }
      if (buf[0] == HANG_UP && terminal >= 0) {
        // Now the kernel sends SIGHUP, and nothing can be read or written any more.
        close(terminal);
        terminal = in = out = fds[P_IN].fd = -1;
      }
    }
    int status;
    if (fds[P_END].revents && waitpid(pid, &status, WNOHANG) == pid) {
      if (out >= 0) carry_rest(out, STDOUT);
      if (fds[P_ERR].fd >= 0) carry_rest(err, STDERR);
      buf[0] = EXIT;
      buf[1] = WIFSIGNALED(status) ? 1 : 0;
      buf[2] = WIFSIGNALED(status) ? WTERMSIG(status) : WEXITSTATUS(status);
      end(3);
    }
    fds[P_OUT].fd = shown > -AHEAD ? out : -1;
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
