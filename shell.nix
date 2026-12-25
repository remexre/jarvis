# The tools to build and run jarvis. Plain nix-shell, not a flake: see README.md.
{
  pkgs ? import (fetchTarball {
    # nixos-26.11 of 2026-12-24
    url = "https://releases.nixos.org/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/nixexprs.tar.xz";
    sha256 = "sha256-NFeUcyPREt8VF1JirGRXZF73xicuJQI7wCI4wKI9Z5I=";
  }) { },
  # The Sail compiler, and what else scripts/build-sail.sh needs. x86-64 only.
  sail ? false,
}:

let
  # Compiles only for the guest and for wasm, so clang goes without the wrapper
  # that adds flags for the host. Just the programs: LLVM's headers must not be
  # in the way when build-cheri.sh compiles another LLVM. Host programs use the
  # shell's gcc, as `cc`.
  llvm-tools = pkgs.buildEnv {
    name = "jarvis-llvm";
    paths = with pkgs.llvmPackages; [
      clang-unwrapped
      lld
      llvm
    ];
    pathsToLink = [ "/bin" ];
  };

  # The release that build-sail.sh would download, made to run on NixOS.
  sail-bin = pkgs.stdenv.mkDerivation {
    name = "sail-0.19.1";
    src = pkgs.fetchurl {
      url = "https://github.com/rems-project/sail/releases/download/0.19.1-linux-binary/sail.tar.gz";
      hash = "sha256-egb2mdyHJLjq5pwxptlx0/Wxs1EhOcGS1B7UtSirtLY=";
    };
    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [ pkgs.gmp pkgs.stdenv.cc.cc.lib ];
    installPhase = "cp -r . $out";
    dontStrip = true;
  };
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
    python3
    rsync
  ] ++ lib.optionals sail [
    dtc
    gmp
    sail-bin # brings its own z3
    zlib
  ];
  SAIL = if sail then sail-bin else null;
}
