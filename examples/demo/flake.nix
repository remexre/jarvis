# A page that shell commands read and change: `nix run .#demo` in jarvis's own directory, or
# `nix run` in a copy of this one. docs/embedding.md explains what the page uses.
{
  description = "Shell commands read and change the page around them, down to its colors.";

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
        site = pkgs.runCommand "demo-site" { } ''
          mkdir $out
          cp ${./index.html} $out/index.html
          cp ${./life.js} $out/life.js
          ln -s ${jarvis-js} $out/jarvis
          ln -s ${cheri-images} $out/images
        '';
        # `nix run` serves it to this computer only. The first two headers let the page use shared
        # memory. Without them, it needs what docs/static-hosting.md says.
        default = pkgs.writeShellScriptBin "jarvis-demo" ''
          export MINISERVE_PORT=8000
          exec ${pkgs.lib.getExe pkgs.miniserve} ${site} --index index.html --interfaces 127.0.0.1 \
            --header "Cross-Origin-Opener-Policy: same-origin" \
            --header "Cross-Origin-Embedder-Policy: require-corp" \
            --header "Cache-Control: no-cache" "$@"
        '';
      });
  };
}
