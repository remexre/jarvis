# flake.nix's default shell for nix-shell, or with `--arg sail true` the one for
# scripts/build-sail.sh.
{
  sail ? false,
  system ? builtins.currentSystem,
  pkgs ? import ./nix/nixpkgs.nix { inherit system; },
}:

import ./nix/shell.nix { inherit pkgs sail; }
