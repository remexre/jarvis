# The tools to build and run jarvis. flake.nix is what calls this.
{
  pkgs,
  # The Sail compiler, and what else scripts/build-sail.sh needs. x86-64 only.
  sail ? false,
}:

let
  inherit (import ./tools.nix { inherit pkgs; }) llvm-tools sail-bin;
in
pkgs.mkShell {
  packages = with pkgs; [
    cargo
    rustc # its standard library includes wasm32-unknown-unknown
    llvm-tools # rustc needs its lld for wasm
    nodejs

    # scripts/build-guest.sh, build-linux.sh and build-cheri.sh
    bc
    bison
    cmake
    curl
    flex
    git
    ninja
    perl
    (python3.withPackages (p: [ p.brotli p.fonttools ]))
    rsync

    # scripts/build-sets.sh
    erofs-utils
    ncurses
    tcl
    zlib
    zstd

    # scripts/build-terminal.sh
    esbuild
  ] ++ lib.optionals sail [
    dtc
    gmp
    sail-bin # brings its own z3
    zlib
  ];
  SAIL = if sail then sail-bin else null;
}
