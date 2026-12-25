# The pieces of jarvis as packages. flake.nix has the same ones, so this is for
# use without flakes: `nix build -f . NAME`. README.md has the names.
{
  system ? builtins.currentSystem,
  pkgs ? import ./nix/nixpkgs.nix { inherit system; },
}:

import ./nix/packages { inherit pkgs; }
