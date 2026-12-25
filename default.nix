# The pieces of jarvis as packages: `nix build -f . NAME`, or `nix build -f . all`.
# README.md has the names, and what CI needs to know.
#
# Not part of the flake in nix/: a flake sees only its own directory, and these
# need the sources out here. Its lock file pins nixpkgs for both.
{
  system ? builtins.currentSystem,
  nixpkgs ? (builtins.fromJSON (builtins.readFile ./nix/flake.lock)).nodes.nixpkgs.locked,
  pkgs ? import (fetchTarball {
    inherit (nixpkgs) url;
    sha256 = nixpkgs.narHash;
  }) { inherit system; },
}:

import ./nix/packages { inherit pkgs; }
