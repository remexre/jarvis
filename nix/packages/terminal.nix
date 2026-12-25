# What the page's terminal loads: scripts/build-terminal.sh, with the sources from
# the store.
{ lib, runCommand, esbuild, python3, unzip, sources }:

runCommand "jarvis-terminal" {
  nativeBuildInputs = [ esbuild unzip (python3.withPackages (p: [ p.brotli p.fonttools ])) ];
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [
      ../../scripts/build-terminal.sh
      ../../scripts/ghostty-web.patch
      ../../scripts/split-font.py
    ];
  };
  GHOSTTY_WEB = sources.ghostty-web;
} ''
  mkdir npm
  tar -xzf ${sources.ghostty-npm} --strip-components=1 -C npm
  unzip -qj ${sources.iosevka} 'WOFF2-Unhinted/IosevkaTerm-*' -d iosevka
  cp -r $src/scripts .
  OUT=$out GHOSTTY_NPM=$PWD/npm IOSEVKA=$PWD/iosevka bash scripts/build-terminal.sh
''
