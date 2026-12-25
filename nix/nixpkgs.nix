# The nixpkgs that flake.lock pins, for default.nix and shell.nix.
{ system ? builtins.currentSystem }:

let
  inherit (builtins.fromJSON (builtins.readFile ../flake.lock)) nodes;
in
import (fetchTarball {
  inherit (nodes.nixpkgs.locked) url;
  sha256 = nodes.nixpkgs.locked.narHash;
}) { inherit system; }
