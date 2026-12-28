# The tests, as packages that build if they pass. Each has the transcript in it.
{
  lib, stdenv, runCommand, nodejs, chromium, chromedriver, dejavu_fonts, makeFontsConf, firefox-unwrapped, geckodriver, nginx, openssl, rust,
  jarvis-run, jarvis-all, jarvis-static, jarvis-terminal, jarvis-wasm, jarvis-jitcheck, jarvis-cosim, sail-stock, guest-programs, linux-images, cheri-images, examples,
}:

let
  # Runs `script` in a tree that has `files` and, where the scripts look for them, the wasm
  # build and, if it is wanted, the native one. `images` go to target/DIR. All that it says is
  # also in the result, as `log`, and if it fails, the last lines say what did: those are what
  # Nix shows.
  check = name: { files ? [ ], native ? true, wasm ? true, dir ? "cheri", images ? null, inputs ? [ ] }: script:
    runCommand "check-${name}" {
      src = lib.fileset.toSource {
        root = ../..;
        fileset = lib.fileset.unions files;
      };
      nativeBuildInputs = [ nodejs ] ++ inputs;
      # For the programs that the scripts wait for. Nix may run many of these at once.
      TIMEOUT = 3600;
      inherit script;
      passAsFile = [ "script" ];
    } ''
      cp -r $src jarvis
      chmod -R u+w jarvis
      cd jarvis
      mkdir -p target/${dir} target/wasm32-unknown-unknown/release $out
      ${lib.optionalString native "ln -s ${jarvis-run}/bin target/release"}
      ${lib.optionalString wasm "ln -s ${jarvis-wasm}/*.wasm target/wasm32-unknown-unknown/release/"}
      ${lib.optionalString (images != null) "ln -s ${images}/* target/${dir}/"}
      export HOME=$PWD
      bash -euo pipefail $scriptPath 2>&1 | tee $out/log || {
        printf '\n== %s failed ==\n' ${name}
        tr -d '\r' <$out/log | grep -aE '^ *(FAIL|error|Error|failed:)|(: | )[1-9][0-9]* (of [0-9]+ parts )?failed|crashed|timed out|waited too long' | tail -n 20 || true
        exit 1
      }
    '';
  # The same in Firefox, for scripts that take the images from target/cheri.
  firefox = firefoxWith cheri-images;
  firefoxWith = images: name: files: script: check name {
    inherit files images;
    native = false;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export FIREFOX=${lib.getExe firefox-unwrapped} FONTCONFIG_FILE=${fonts}
    export RUST_LOG=off # it always complains that it has no telemetry to delete
    ${script}
  '';

  fonts = makeFontsConf { fontDirectories = [ dejavu_fonts ]; };
  web = script: [ script ../../web ];
  # The program that serves an example.
  site = name: lib.getExe examples.${name}.packages.${stdenv.hostPlatform.system}.default;
  files = web ../../scripts/check-files.sh;
  boot = [
    ../../scripts/check-linux.sh
    ../../linux/check.txt
    ../../web/jarvis/file-disks.js
    ../../web/jarvis/hart.js
    ../../web/jarvis/package.json
    ../../web/jarvis/platform.js
    ../../web/package.json
    ../../web/prompt.js
    ../../web/run-linux.js
  ];
in
{
  # cargo test, for all of the workspace.
  rust = rust {
    name = "check-rust";
    crates = [ "9p" "core" "cosim" "jitcheck" "run" "wasm" ];
    files = [
      ../../crates/9p/tests
      ../../crates/core/tests
      ../../crates/cosim/sail/rv32y.json
      ../../crates/run/examples
    ];
    buildPhase = "cargo test --offline --release 2>&1 | tee log";
    installPhase = "install -D log -t $out";
  };

  # The bare-metal programs, native and wasm.
  guest = check "guest" { files = [ ../../web/jarvis/hart.js ../../web/jarvis/package.json ../../web/package.json ../../web/run.js ]; } ''
    target/release/jarvis-run ${guest-programs}/*.elf
    target/release/jarvis-run --purecap ${guest-programs}/purecap-only/*.elf
    node web/run.js ${guest-programs}/*.elf
  '';

  # Compiled code against the interpreter, on random programs.
  jit = check "jit" { files = [ ../../scripts/check-jit.mjs ../../web/jarvis/hart.js ../../web/jarvis/package.json ]; native = false; } ''
    node scripts/check-jit.mjs --tests 20000 --wasm ${jarvis-jitcheck}/*.wasm
    node scripts/check-jit.mjs --tests 1000 --refuse --wasm ${jarvis-jitcheck}/*.wasm
  '';

  # Both kernels to a shell and through their self-tests, native and wasm.
  linux = check "linux" { files = boot; dir = "linux"; images = linux-images; } ''
    bash scripts/check-linux.sh
    cp target/linux/*.txt $out/
  '';
  cheri = check "cheri" { files = boot; images = cheri-images; } ''
    bash scripts/check-linux.sh cheri
    cp target/cheri/*.txt $out/
  '';

  # The programs on the disks, vim, tmux and git too, here and in a directory of the host.
  sets = check "sets" { files = [ ../../scripts/check-sets.sh ]; wasm = false; images = cheri-images; } ''
    bash scripts/check-sets.sh
    HOST=1 bash scripts/check-sets.sh
  '';

  # gdb, natively and in Firefox.
  gdb = check "gdb" { files = [ ../../scripts/check-gdb.sh ]; wasm = false; images = cheri-images; } ''
    bash scripts/check-gdb.sh
  '';
  gdb-firefox = firefox "gdb-firefox" (web ../../scripts/check-gdb.sh) "bash scripts/check-gdb.sh firefox";

  # Directories of the host.
  files = check "files" { inherit files; images = cheri-images; } ''
    bash scripts/check-files.sh
    bash scripts/check-files.sh node
  '';
  files-firefox = firefox "files-firefox" files ''
    ln -s ${jarvis-run}/bin target/release
    bash scripts/check-files.sh firefox
  '';
  # What the browser keeps, and directories that the user picks.
  store = check "store" { inherit files; native = false; images = cheri-images; } "bash scripts/check-files.sh store";
  home-firefox = firefox "home-firefox" files "bash scripts/check-files.sh home";
  folder-chromium = check "folder-chromium" {
    inherit files;
    native = false;
    images = cheri-images;
    inputs = [ chromedriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export CHROMIUM=${lib.getExe chromium}
    # Its sandbox does not fit into this one, and it crashes without fonts.
    export CHROMIUM_FLAGS="--no-sandbox --disable-dev-shm-usage" FONTCONFIG_FILE=${fonts}
    bash scripts/check-files.sh folder
  '';

  # JavaScript processes, under Node and in Firefox.
  js = check "js" { files = web ../../scripts/check-js.sh; native = false; images = cheri-images; } "bash scripts/check-js.sh";
  js-firefox = firefox "js-firefox" (web ../../scripts/check-js.sh) "bash scripts/check-js.sh firefox";

  # Files and commands of the page.
  page = check "page" { files = web ../../scripts/check-page.sh; native = false; images = cheri-images; } "bash scripts/check-page.sh";
  page-firefox = firefox "page-firefox" (web ../../scripts/check-page.sh) "bash scripts/check-page.sh firefox";
  # examples/demo, examples/terminals and examples/playground, projects of their own that are pages.
  demo-firefox = firefoxWith null "demo-firefox" ([ ../../examples/demo/check.txt ] ++ web ../../scripts/check-demo.sh)
    "bash scripts/check-demo.sh ${site "demo"}";
  terminals-firefox = firefoxWith null "terminals-firefox" [ ../../web ] "node web/check-terminals.js ${site "terminals"} --shots $out";
  playground-firefox = firefoxWith null "playground-firefox" [ ../../web ]
    "node web/check-playground.js ${site "playground"} ${examples.playground.packages.${stdenv.hostPlatform.system}.site} --shots $out";

  # All of them on one server, behind nginx with https, as docs/static-hosting.md has it.
  all-firefox = firefoxWith null "all-firefox" [ ../../web ] ''
    export PATH=$PATH:${lib.makeBinPath [ nginx openssl ]}
    node web/check-all.js ${lib.getExe jarvis-all} --shots $out
  '';

  # Programs that are run from outside the guest.
  exec = check "exec" { files = [ ../../web ]; native = false; images = cheri-images; } "node web/check-exec.js";
  exec-firefox = firefox "exec-firefox" [ ../../web ] "node web/check-exec.js --page";

  # Keys, mouse and clipboard in the page's terminal.
  terminal-firefox = firefox "terminal-firefox" (web ../../scripts/check-terminal.sh) "bash scripts/check-terminal.sh --shots $out";

  # The page from servers that know nothing of it.
  static-firefox = firefox "static-firefox" (web ../../scripts/check-static.sh) "SITE=${jarvis-static} bash scripts/check-static.sh";
} // lib.optionalAttrs stdenv.hostPlatform.isx86_64 {
  # examples/env, a project of its own that uses jarvis, under Node and in Firefox.
  example = examples.env.checks.x86_64-linux.node;
  example-firefox = firefoxWith null "example-firefox" [ ../../web ] "node web/check-example.js ${examples.env.packages.x86_64-linux.default}";
} // lib.optionalAttrs (sail-stock != null) {
  # Random programs in lockstep with the unmodified Sail model.
  sail = check "sail" { native = false; wasm = false; inputs = [ jarvis-cosim ]; } ''
    jarvis-cosim ${sail-stock}/stock.so reset
    jarvis-cosim ${sail-stock}/stock.so random --tests 5000
    jarvis-cosim profile.so bursts --tests 5000
  '';
}
