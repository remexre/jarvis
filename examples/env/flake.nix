# A project of its own that has jarvis in it: tasks for somebody to do in a machine that starts
# over for each. Copy this directory to begin another. docs/embedding.md explains what it uses.
{
  inputs.jarvis.url = "github:remexre/jarvis";
  # The one that jarvis's packages were built with, so that the cache has them.
  inputs.nixpkgs.follows = "jarvis/nixpkgs";

  nixConfig = {
    extra-substituters = [ "https://jarvis.cachix.org" ];
    extra-trusted-public-keys = [ "jarvis.cachix.org-1:PLwkGp2uGiEmEmYluKYonOpFuF0AFlSbyybcf28TEUo=" ];
  };

  outputs = { self, nixpkgs, jarvis }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      inherit (jarvis.packages.${system}) jarvis-js jarvis-run;

      # jarvis's programs for the guest, and one more. docs/packages.md
      guest = jarvis.legacyPackages.${system}.guest.overrideScope (final: prev: {
        grade = final.mkPackage {
          name = "grade";
          src = ./guest;
          gnu = false;
          outputs = [ "out" ];
          buildPhase = "$CC $CFLAGS -Wall -o grade grade.c";
          installPhase = "install -D grade -t $root/usr/bin";
        };
      });
    in
    {
      packages.${system} = {
        inherit (guest) grade;
        # What the machine boots from: no compiler, and no editor.
        images = guest.mkImages {
          name = "env-images";
          disks = p: { base = p.sets.base ++ [ p.grade ]; };
        };
        # A site, and a program for Node: `node result/main.js`
        default = pkgs.runCommand "env" { nativeBuildInputs = [ pkgs.typescript ]; } ''
          mkdir -p $out/node_modules node_modules
          ln -s ${jarvis-js} node_modules/jarvis
          cp -r ${./src} src
          cp ${./package.json} package.json
          cp ${./tsconfig.json} tsconfig.json
          tsc --outDir $out
          cp src/index.html package.json $out/
          # Pages get it from here, and so does Node.
          cp -r ${jarvis-js} $out/jarvis
          ln -s ../jarvis $out/node_modules/jarvis
          # For servers that do not send the headers for shared memory.
          echo 'importScripts("jarvis/isolate-worker.js");' >$out/isolate-worker.js
          cp -rL ${self.packages.${system}.images} $out/images
        '';
      };

      checks.${system}.node = pkgs.runCommand "env-node" { nativeBuildInputs = [ pkgs.nodejs ]; } ''
        node ${self.packages.${system}.default}/main.js 2>&1 | tee $out
      '';

      devShells.${system}.default = pkgs.mkShell {
        packages = [ pkgs.nodejs pkgs.typescript jarvis-run ];
        # `tsc` and editors find jarvis there, and Node does too.
        shellHook = "mkdir -p node_modules && ln -sfn ${jarvis-js} node_modules/jarvis";
      };
    };
}
