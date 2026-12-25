{
  description = "A software RV32Y machine that runs CHERI Linux, native and in wasm";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";

  outputs =
    { self, nixpkgs }:
    let
      eachSystem = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (
        system: f nixpkgs.legacyPackages.${system});
      jarvis = pkgs: import ./default.nix { inherit pkgs; };
    in
    {
      # Each piece by name, and `all` and `checks`, which link to the others.
      packages = eachSystem jarvis;
      checks = eachSystem (pkgs: (jarvis pkgs).checks.each);

      # `nix run`
      apps = eachSystem (pkgs: {
        default = {
          type = "app";
          program = nixpkgs.lib.getExe (jarvis pkgs).jarvis-run;
          meta.description = "Runs Linux or bare-metal programs on jarvis";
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
