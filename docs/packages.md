# Packages for the guest

Every program of the guest that is not in the initramfs has a package of its own, in `pkgs/`, and
functions put packages on disks and disks into images. With Nix:

```sh
nix build -L .#guest.git          # one package, with its log
nix log .#guest.git               # the log of one that is built already
nix build .#guest.git^man         # its manual pages
nix build .#cheri-images          # everything that a machine boots from, with the usual disks
```

[userland.md](userland.md) says what the programs are, and what we had to change in them.

## Images with what you want

```nix
let guest = jarvis.legacyPackages.${system}.guest;
in guest.mkImages {
  name = "small-images";
  disks = p: { base = p.sets.base ++ [ p.git p.sqlite ]; };
}
```

The result is a directory for `jarvis-run linux --dir`, [`boot({ images })`](embedding.md) or
`node web/serve.js --dir`.

| `mkImages` | |
|---|---|
| `disks` | a function from all packages to the disks: for each name, a list of packages, or a disk. `p: p.sets`, the usual ones, if left out. A disk hides the files of those whose names sort after its own. There can be eight |
| `name` | of the result |
| `profile` | a file with lines for the guest to run, for the list of code that [pages compile first](speed.md#profiles). `null` for none. That takes a minute or two each time that a disk changes |
| `kernel`, `firmware`, `rootfs` | others than jarvis's own |

| | |
|---|---|
| `p.sets` | lists of packages: `base` (bash, coreutils and so on, and accounts), `tools` (vim, tmux, git, curl, SQLite and others), `dev` (clang and libraries), `gdb`, `man` (manual pages) |
| `mkDisk NAME PACKAGES` | one disk. It fails, and says so, if two packages have the same file |
| `mkManual PACKAGES` | a package with the manual pages of others, and their index |

A page fetches a disk piece by piece as it is read, and a list of its files when it starts. So a
disk costs a visitor little if nothing on it is used.

Without `shadow` and `opendoas`, there is no `user`, and everything runs as root, `exec()` too.

## A package of your own

```nix
guest.overrideScope (final: prev: {
  greet = final.mkPackage {
    name = "greet";
    src = ./greet;            # greet.c and nothing else
    gnu = false;              # no `configure`
    outputs = [ "out" ];      # no manual page
    buildPhase = "$CC $CFLAGS -o greet greet.c";
    installPhase = "install -D greet -t $root/usr/bin";
  };
})
```

What comes out is `guest` with `greet` in it, whose `mkImages` has `p.greet`. In
[`examples/env`](../examples/env/flake.nix) this is part of a whole project. In this repository,
`pkgs/NAME/default.nix` is a function that is called with what it asks for, as in nixpkgs: `ncurses`
is the guest's, `host.ncurses` the building machine's, and what the guest does not have, such as
`bison`, is nixpkgs' in any case. `pkgs/less` is a simple one, and `pkgs/bash` one with a patch.

`mkPackage` is `stdenv.mkDerivation`, so phases, `patches`, `nativeBuildInputs` and so on are as
usual, with the guest's tools in `$CC`, `$AR` and the like. Besides:

| | |
|---|---|
| `libraries` | packages of the guest to compile and link with. They have an output `dev` |
| `gnu` | `false` if there is no `configure`, or it is not like GNU's. Otherwise it gets what cross compiling needs |
| `$root` | where to install to: what goes to `$root/usr` is on `/usr` in the guest. `make install` does so by itself, with `DESTDIR` |
| `keep` | which directories of `/usr` to keep: `bin`, `sbin` and `libexec`, if left out |
| `drop` | which files in those not to, as patterns, `"bin/*-old"` |
| `outputs` | `out` for what goes on a disk, `man` for the manual pages, and `dev` for headers and libraries |
| `CFLAGS`, `CPPFLAGS`, `LDFLAGS` | in place of `-O2` or besides what `libraries` needs |
| `passthru.setuid` | files that run as root, whoever starts them |
| `passthru.first` | files to put at the beginning of the disk, since they are read at every start |

Everything is linked statically: there are no shared libraries. Files need not be compiled at all,
so a package can as well be scripts or data, with
`runCommand "tasks" { } "mkdir -p $out/share; cp -r ${./tasks} $out/share/tasks"`.

Files for one run only are better off with [`writeFile()`](embedding.md#running-programs) or in a
[mount](host-files.md), which need no new disk.

## What takes long

| | |
|---|---|
| `cheri-llvm` | the cross compiler. An hour on 4 cores, and everything needs it |
| `guest.llvm` | clang for the guest. As long again. Only the set `dev` needs it, so images without that do not |
| `guest.gdb`, `cheri-kernel` | some minutes |
| all others | seconds to two minutes each |

[jarvis.cachix.org](../README.md#nix-packages) has all of them, as long as
[CI](../README.md#ci) has built the same version. A project that takes jarvis as an input has to
name the cache itself: Nix reads `nixConfig` only from the flake that it is called with. And it has
to leave jarvis's own nixpkgs alone, with `inputs.nixpkgs.follows = "jarvis/nixpkgs"` and not the
other way round, or everything is built again.
