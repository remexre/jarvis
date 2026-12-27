{ mkPackage, ubuntu, ncurses }:

mkPackage {
  pname = "bash";
  version = "5.2.21";
  src = ubuntu "main/b/bash/bash_5.2.21.orig.tar.xz"
    "ec21ab4efd6bd7a6e2802fbda622b81bfc43a8095d721234d4bf075797683014";
  patches = [ ./bash.patch ];
  libraries = [ ncurses ];
  # The two files in /etc are where Gentoo has them: linux/etc/bash.
  CPPFLAGS = ''-DSYS_BASHRC='"/etc/bash/bashrc"' -DSYS_BASH_LOGOUT='"/etc/bash/bash_logout"' '';
  drop = [ "bin/bashbug" "share/man/man1/bashbug.1" ];
  configureFlags = [
    # Its generators for the build machine are not C23, which new compilers take them for.
    "CC_FOR_BUILD=cc -std=gnu17"
    "--without-bash-malloc" "--with-curses"
    # What it would find out by running programs.
    "bash_cv_termcap_lib=libncursesw" "bash_cv_func_sigsetjmp=present" "bash_cv_getcwd_malloc=yes"
    "bash_cv_job_control_missing=present" "bash_cv_sys_named_pipes=present" "bash_cv_wcontinued_broken=no"
    "ac_cv_func_strtoimax=yes" "bash_cv_func_strtoimax=no" "bash_cv_printf_a_format=yes" "bash_cv_unusable_rtsigs=no"
  ];
}
