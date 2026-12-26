# What the programs on the disks mostly run, for pages to compile that first: see
# docs/speed.md.
{ lib, runCommand, jarvis-run, images }:

runCommand "cheri-profile" {
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [ ../../linux/profile.txt ../../scripts/build-profile.sh ];
  };
} ''
  mkdir $out
  DIR=${images} JARVIS_RUN=${jarvis-run}/bin/jarvis-run bash $src/scripts/build-profile.sh $out/profile
''
