# jarvis's own page and those of all examples, on one server: `nix run .#all`. What is in
# examples/ is here by itself, on the systems that it has packages for: its line on the first page
# is its flake's `description`.
{
  lib, stdenv, runCommand, writeText, writeShellScriptBin, nodejs-slim, miniserve,
  jarvis-static, jarvis-js, cheri-images, examples,
}:

let
  inherit (stdenv.hostPlatform) system;
  pages = [
    { name = "terminal"; title = "Terminal"; description = "Bash, vim, git, tmux, gdb and a C compiler. Your browser keeps what is in /home."; }
  ] ++ lib.mapAttrsToList (name: { packages, description, ... }: {
    inherit name description;
    site = packages.${system}.site or packages.${system}.default;
  }) (lib.filterAttrs (_: e: e.packages ? ${system}) examples);

  site = runCommand "jarvis-all-site" {
    nativeBuildInputs = [ nodejs-slim ];
    src = lib.fileset.toSource {
      root = ../..;
      fileset = lib.fileset.unions [ ../../scripts/build-all.mjs ../../scripts/pack.mjs ../../examples/index.html ];
    };
  } ''
    node $src/scripts/build-all.mjs $out ${writeText "pages.json" (builtins.toJSON pages)} \
      --static ${jarvis-static} --images ${cheri-images} --library ${jarvis-js}
  '';
in
# To this computer only, unless --interfaces says more. docs/static-hosting.md has what to put
# in front of it for others.
(writeShellScriptBin "jarvis-all" ''
  export MINISERVE_PORT=''${MINISERVE_PORT:-8000} MINISERVE_INTERFACE=''${MINISERVE_INTERFACE:-127.0.0.1}
  exec ${lib.getExe miniserve} ${site} --index index.html \
    --header "Cross-Origin-Opener-Policy: same-origin" \
    --header "Cross-Origin-Embedder-Policy: require-corp" \
    --header "Cache-Control: no-cache" "$@"
'').overrideAttrs { passthru = { inherit site; }; }
