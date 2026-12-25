# nix/flake.nix for nix-shell: its default shell, or with `--arg sail true` the
# one for scripts/build-sail.sh.
{
  sail ? false,
  system ? builtins.currentSystem,
}:

let
  flake-compat = import (fetchTarball {
    url = "https://github.com/NixOS/flake-compat/archive/5edf11c44bc78a0d334f6334cdaf7d60d732daab.tar.gz";
    sha256 = "0yqfa6rx8md81bcn4szfp0hjq2f3h9i8zjzhqqyfqdkrj5559nmw";
  });
  # An outPath, so that flake-compat does not look for a git repository: Nix
  # cannot open one with SHA-256 object names.
  flake = flake-compat { src = { outPath = ./nix; }; };
in
flake.outputs.devShells.${system}.${if sail then "sail" else "default"}
