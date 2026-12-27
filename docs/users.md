# Who you are in the guest

You log in as `user`, with a home in `/home/user` and bash. What needs root goes through
`doas`, which asks for no password:

```sh
doas useradd bob                  # one command
doas -s                           # a shell as root, or as somebody else with -u bob
```

- **doas** is [OpenDoas][opendoas] 6.8.2, without PAM. `/etc/doas.conf` lets `user` be anybody,
  and keeps the environment, for `LANG` and `COLORTERM`. Root may use it too, so that a
  script with `doas` in it works for both.
- **shadow** 4.17.4 has `useradd`, `usermod`, `userdel`, `passwd`, `su`, `login`, `chsh`,
  `gpasswd`, `newgrp`, `vipw` and the rest of them, without PAM, and hashes passwords with
  SHA-512. The accounts that come with the machine, `user` and root, have no password, so
  nobody gets in with one until `doas passwd user` sets it. `su -` to root needs one, `doas -s`
  does not.
- **bash** reads Gentoo's `/etc/bash/bashrc`, with its colored prompt, its window title, and
  colors in `ls`, `grep` and `diff`. A new home gets Gentoo's `.bashrc` and `.bash_profile`,
  which have room for your own. `linux/etc/bash` has the files and where they are from.

[opendoas]: https://github.com/Duncaen/OpenDoas

## What stays

`/etc` is in memory. So **accounts, passwords and changes to `/etc` are gone when the machine
stops**, and so is what root puts into `/usr`. `user` is there again at each start, with the
same number, 1000. In the page, `/home` stays, with the owners of files, but only as numbers:
the first `useradd` of each run makes user 1001, so files belong to the right one if accounts
are made in the same order, or with `useradd -u NUMBER`. A script in your home that makes
them is the way to have them each time.

**What was in `/home` before** there was a `user`: `/home` itself was root's home then. The
first start moves all of it to `/home/user` and gives it to `user`, says so, and leaves a
file `/home/.moved`. Nothing is overwritten. An absolute path such as `/home/project`, in a
script or in git's worktrees, needs the `/user` added. Directories of the host that are
mounted on `/home` are left as they are.

## Files from outside

What `--mount` gives the guest, and folders picked in the page, are `user`'s
([host-files.md](host-files.md)). `--mount DIR:/home/user` makes DIR the home itself, and
nothing is copied into it.

## What accounts protect, and what not

They work as on any Linux, setuid programs included. their packages list those, in `setuid`. But
a [JavaScript process](js-processes.md) of anybody has the page's own powers, and anybody may
start one. So accounts are no wall against a program that you would not run in the page.

- **gdb** needs root's powers to call functions of a program. The switch
  `cheri.ptrace_forge_cap` gives them to every debugger, for processes that it may trace
  anyway, and is on when `user` logs in: [debugging.md](debugging.md).
- **`poweroff`** wants `doas`. Leaving the first shell stops the machine as before.
- **git** refuses to work in somebody else's repository, so `doas git` in one of yours says
  that its owner is dubious.

## When you are root after all

Without the disks (`--no-disks`), and with the stock kernel, there is no `doas`, so you are
root there, in BusyBox's shell. A script that types at the console finds the prompt with
`web/prompt.js` or `jarvis_core::boot::at_prompt`: it ends in `$ ` for `user` and in `# ` for
root, with a color in between.

## How it is made

`/init` sets up the home and runs `login -f user` at the console.
[More terminals](embedding.md#more-terminals) get their login shell from `/bin/pageexec`, without
`login`. `linux/etc` has the files of `/etc`, and `pkgs/shadow` and `pkgs/opendoas` are the programs, which are on the disk `base`. Nix lets nobody
make a set-user-id file, so `mkDisk` sets that bit when it packs the image.

`usercheck` in the guest checks all this, `scripts/check-sets.sh` runs it, and
`scripts/check-files.sh store` checks the move from an old `/home`, also when it is cut short.

With shadow: `pkgs/shadow/shadow.patch` puts `login` and `su` into `/usr` too, and has it run
the guest's shell and not that of the machine that it was built on.
