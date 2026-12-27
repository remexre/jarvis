# Packages that go together, as lists: the disks of `cheri-images`. The first ones of a list are
# at the beginning of the disk, whose first megabytes every visitor fetches.
self:

let
  sets = with self; {
    # bash, which is then the shell, accounts, and the usual tools.
    base = [ bash shadow opendoas coreutils make findutils diffutils patch sed grep gawk less ];
    tools = [ vim tmux git mandoc util-linux iproute2 curl cacert sqlite file ];
    # To compile there.
    dev = [ clang libc libcxx ncurses sqlite.dev ];
    gdb = [ gdb ];
    # The manual pages of the first two. Where two have a page of the same name, the first wins,
    # as its program does.
    man = [ (mkManual (sets.base ++ sets.tools)) ];
  };
in
sets
