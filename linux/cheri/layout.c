// Prints the layout of the structs that docs/cheri-linux.md lists: offset and
// size of each field. Run it in the guest.
#define _GNU_SOURCE
#include <stdio.h>
#include <stddef.h>
#include <signal.h>
#include <sys/uio.h>
#include <sys/socket.h>
#include <sys/epoll.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/resource.h>
#include <poll.h>
#include <sys/ptrace.h>
#include <sys/auxv.h>
#include <link.h>
#include <ucontext.h>
#include <fcntl.h>
#include <linux/sched.h>
#include <linux/futex.h>
#include <linux/aio_abi.h>
#include <linux/io_uring.h>
#include <linux/posix_types.h>
#include <linux/openat2.h>
#define S(t) printf("%s size %zu align %zu\n", #t, sizeof(t), _Alignof(t))
#define F(t, f) printf("  %-22s %3zu %3zu\n", #f, offsetof(t, f), sizeof(((t *)0)->f))
int main(void) {
  S(struct iovec); F(struct iovec, iov_base); F(struct iovec, iov_len);
  S(struct msghdr); F(struct msghdr, msg_name); F(struct msghdr, msg_namelen); F(struct msghdr, msg_iov); F(struct msghdr, msg_iovlen); F(struct msghdr, msg_control); F(struct msghdr, msg_controllen); F(struct msghdr, msg_flags);
  S(struct epoll_event); F(struct epoll_event, events); F(struct epoll_event, data);
  S(struct sigevent); F(struct sigevent, sigev_value); F(struct sigevent, sigev_signo); F(struct sigevent, sigev_notify);
  S(stack_t); F(stack_t, ss_sp); F(stack_t, ss_flags); F(stack_t, ss_size);
  S(siginfo_t); F(siginfo_t, si_signo); F(siginfo_t, si_errno); F(siginfo_t, si_code); F(siginfo_t, si_addr); F(siginfo_t, si_pid); F(siginfo_t, si_uid); F(siginfo_t, si_status); F(siginfo_t, si_value);
  S(ucontext_t); F(ucontext_t, uc_flags); F(ucontext_t, uc_link); F(ucontext_t, uc_stack); F(ucontext_t, uc_sigmask); F(ucontext_t, uc_mcontext);
  S(struct clone_args); F(struct clone_args, flags); F(struct clone_args, pidfd); F(struct clone_args, child_tid); F(struct clone_args, parent_tid); F(struct clone_args, exit_signal); F(struct clone_args, stack); F(struct clone_args, stack_size); F(struct clone_args, tls); F(struct clone_args, set_tid); F(struct clone_args, set_tid_size); F(struct clone_args, cgroup);
  S(struct robust_list_head); F(struct robust_list_head, list); F(struct robust_list_head, futex_offset); F(struct robust_list_head, list_op_pending);
  S(struct iocb); F(struct iocb, aio_data); F(struct iocb, aio_lio_opcode); F(struct iocb, aio_buf); F(struct iocb, aio_nbytes); F(struct iocb, aio_offset);
  S(struct io_event); S(struct io_uring_sqe); S(struct io_uring_cqe); S(struct stat); S(struct timespec); S(struct flock); S(struct rusage); S(struct pollfd); S(struct open_how); S(ElfW(auxv_t)); S(sigset_t);
}
