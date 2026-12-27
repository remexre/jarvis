# The library for pages and Node, as a package to put into node_modules: docs/embedding.md. The
# declarations for TypeScript are made from its comments, which this checks too.
{ lib, runCommand, typescript, jarvis-terminal, jarvis-wasm }:

runCommand "jarvis-js" {
  nativeBuildInputs = [ typescript ];
  src = lib.fileset.toSource {
    root = ../../web/jarvis;
    fileset = ../../web/jarvis;
  };
} ''
  mkdir $out
  tsc -p $src --outDir $out
  # Comments in JavaScript cannot say this.
  echo 'export type * from "./types.js";' >>$out/index.d.ts
  cp $src/{*.js,types.d.ts,package.json} ${jarvis-wasm}/jarvis_wasm.wasm $out/
  cp -rL ${jarvis-terminal} $out/terminal
''
