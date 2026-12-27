{
  description = "A software RV32Y machine that runs CHERI Linux, native and in wasm";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";

  # What CI has built. Nix asks whether to trust it.
  nixConfig = {
    extra-substituters = [ "https://jarvis.cachix.org" ];
    extra-trusted-public-keys = [ "jarvis.cachix.org-1:PLwkGp2uGiEmEmYluKYonOpFuF0AFlSbyybcf28TEUo=" ];
  };

  outputs =
    { self, nixpkgs }:
    let
      eachSystem = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (
        system: f nixpkgs.legacyPackages.${system});
      jarvis = pkgs: import ./nix/packages { inherit pkgs example; };
      # As a flake that has this one as an input.
      example = (import ./examples/env/flake.nix).outputs { self = example; jarvis = self; inherit nixpkgs; };
    in
    {
      # Each piece by name, and `all`, which links to the others.
      packages = eachSystem (pkgs: (jarvis pkgs).packages);
      # `guest` has the programs for the guest, such as guest.bash, and the functions that put
      # them on disks: docs/packages.md
      legacyPackages = eachSystem (pkgs: { inherit (jarvis pkgs) guest; });
      # `nix flake check -L`, or one: `nix build -L .#checks.x86_64-linux.js`
      checks = eachSystem (pkgs: (jarvis pkgs).checks);

      # `nix run`
      apps = eachSystem (pkgs: {
        default = {
          type = "app";
          program = nixpkgs.lib.getExe (jarvis pkgs).packages.jarvis-web;
          meta.description = "Serves the page, with CHERI Linux";
        };
      });

      devShells = eachSystem (pkgs: {
        default = import ./nix/shell.nix { inherit pkgs; };
      } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isx86_64 {
        # With what scripts/build-sail.sh needs.
        sail = import ./nix/shell.nix { inherit pkgs; sail = true; };
      });
    };
}
