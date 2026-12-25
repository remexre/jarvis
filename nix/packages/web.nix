# The page and the Node runners, beside the wasm build where they look for it.
# bin/jarvis-web serves the page with CHERI Linux: `nix run -f . jarvis-web`.
{ lib, runCommand, makeWrapper, nodejs-slim, jarvis-wasm, cheri-images }:

runCommand "jarvis-web" {
  nativeBuildInputs = [ makeWrapper ];
  web = lib.fileset.toSource {
    root = ../..;
    fileset = ../../web;
  };
  meta.mainProgram = "jarvis-web";
} ''
  share=$out/share/jarvis
  mkdir -p $share/target/wasm32-unknown-unknown/release
  cp -r $web/web $share/
  cp ${jarvis-wasm}/*.wasm $share/target/wasm32-unknown-unknown/release/
  makeWrapper ${lib.getExe nodejs-slim} $out/bin/jarvis-web \
    --add-flags "$share/web/serve.mjs --dir ${cheri-images}"
''
