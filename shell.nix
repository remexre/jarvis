# The tools to build and run jarvis. Plain nix-shell, not a flake: see README.md.
{
  pkgs ? import (fetchTarball {
    # nixos-26.11 of 2026-12-24
    url = "https://releases.nixos.org/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/nixexprs.tar.xz";
    sha256 = "sha256-NFeUcyPREt8VF1JirGRXZF73xicuJQI7wCI4wKI9Z5I=";
  }) { },
}:

pkgs.mkShell {
  packages = with pkgs; [
    cargo
    rustc # its standard library includes wasm32-unknown-unknown
    lld # links the wasm
    nodejs
  ];
}
