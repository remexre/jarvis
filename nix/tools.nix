# Tools that both the shell and the packages use.
{ pkgs }:

{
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
}
