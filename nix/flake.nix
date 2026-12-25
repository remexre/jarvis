{
  description = "The tools to build and run jarvis";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz";

  outputs =
    { self, nixpkgs }:
    let
      shell = system: args: import ./shell.nix ({ pkgs = nixpkgs.legacyPackages.${system}; } // args);
    in
    {
      devShells = {
        x86_64-linux = {
          default = shell "x86_64-linux" { };
          # With what scripts/build-sail.sh needs.
          sail = shell "x86_64-linux" { sail = true; };
        };
        aarch64-linux.default = shell "aarch64-linux" { };
      };
    };
}
