# Everything that the page needs, in one directory for any web server.
{ lib, runCommand, nodejs-slim, jarvis-terminal, jarvis-wasm, cheri-images }:

runCommand "jarvis-static" {
  nativeBuildInputs = [ nodejs-slim ];
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions [ ../../scripts/build-static.mjs ../../scripts/pack.mjs ../../web ];
  };
} ''
  node $src/scripts/build-static.mjs $out --dir ${cheri-images} --terminal ${jarvis-terminal} \
    --wasm ${jarvis-wasm}/jarvis_wasm.wasm
''
