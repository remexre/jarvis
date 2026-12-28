{
  description = "A software RV32Y machine that runs CHERI Linux, native and in wasm";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";

  outputs =
    { self, nixpkgs }:
    let
      eachSystem = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (
        system: f nixpkgs.legacyPackages.${system});
      jarvis = pkgs: import ./nix/packages { inherit pkgs examples; };
      # As flakes that have this one as an input.
      examples = nixpkgs.lib.mapAttrs (name: _:
        let flake = import ./examples/${name}/flake.nix; in
        flake.outputs { self = examples.${name}; jarvis = self; inherit nixpkgs; } // { inherit (flake) description; }
      ) (nixpkgs.lib.filterAttrs (_: type: type == "directory") (builtins.readDir ./examples));
    in
    {
      # Each piece by name, and `all`, which links to the others.
      packages = eachSystem (pkgs: (jarvis pkgs).packages);
      # `guest` has the programs for the guest, such as guest.bash, and the functions that put
      # them on disks: docs/packages.md
      legacyPackages = eachSystem (pkgs: { inherit (jarvis pkgs) guest; });
      # `nix flake check -L`, or one: `nix build -L .#checks.x86_64-linux.js`
      checks = eachSystem (pkgs: (jarvis pkgs).checks);

      # `nix run`, and `nix run .#demo`, `.#terminals` and `.#playground`, or `.#all` for all of
      # them on one server. That is not `nix build .#all`, which is every package.
      apps = eachSystem (pkgs:
        let
          app = package: description: {
            type = "app";
            program = nixpkgs.lib.getExe package;
            meta = { inherit description; };
          };
          example = name: app examples.${name}.packages.${pkgs.stdenv.hostPlatform.system}.default examples.${name}.description;
        in
        {
          default = app (jarvis pkgs).packages.jarvis-web "Serves the page, with CHERI Linux";
          all = app (jarvis pkgs).packages.jarvis-all "Serves that page and those of all examples";
          demo = example "demo";
          terminals = example "terminals";
          playground = example "playground";
        });

      devShells = eachSystem (pkgs: {
        default = import ./nix/shell.nix { inherit pkgs; };
      } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isx86_64 {
        # With what scripts/build-sail.sh needs.
        sail = import ./nix/shell.nix { inherit pkgs; sail = true; };
      });
    };
}
