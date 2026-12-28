# C on a page, with the line where a memory bug faults: `nix run .#playground` in jarvis's own
# directory, or `nix run` in a copy of this one. docs/embedding.md explains what the page uses.
{
  description = "Write C, run it, and see the line where a memory bug faults, and why.";

  inputs.jarvis.url = "github:remexre/jarvis";
  # The one that jarvis is built with, so that nothing is built twice.
  inputs.nixpkgs.follows = "jarvis/nixpkgs";

  outputs = { self, nixpkgs, jarvis }: {
    packages = nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        inherit (jarvis.packages.${system}) jarvis-js cheri-images;
      in
      rec {
        site = pkgs.runCommand "playground-site" { } ''
          mkdir $out
          cp ${./index.html} $out/index.html
          cp ${./explain.js} $out/explain.js
          cp ${./run.gdb} $out/run.gdb
          cp -r ${./samples} $out/samples
          ln -s ${jarvis-js} $out/jarvis
          echo 'importScripts("jarvis/isolate-worker.js");' >$out/isolate-worker.js
          ln -s ${cheri-images} $out/images
        '';
        # `nix run` serves it to this computer only. The first two headers let the page use shared
        # memory. From a server without them, isolate-worker.js adds them.
        default = pkgs.writeShellScriptBin "jarvis-playground" ''
          export MINISERVE_PORT=8000
          exec ${pkgs.lib.getExe pkgs.miniserve} ${site} --index index.html --interfaces 127.0.0.1 \
            --header "Cross-Origin-Opener-Policy: same-origin" \
            --header "Cross-Origin-Embedder-Policy: require-corp" \
            --header "Cache-Control: no-cache" "$@"
        '';
      });
  };
}
