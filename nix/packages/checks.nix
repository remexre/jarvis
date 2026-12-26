# The tests, as packages that build if they pass. Each has the transcript in it.
{
  lib, runCommand, nodejs, chromium, chromedriver, dejavu_fonts, makeFontsConf, firefox-unwrapped, geckodriver, rust,
  jarvis-run, jarvis-static, jarvis-terminal, jarvis-wasm, jarvis-jitcheck, jarvis-cosim, sail-stock, guest-programs, linux-images, cheri-images,
}:

let
  # Runs `script` in a tree that has `files` and, where the scripts look for
  # them, the wasm build and, if it is wanted, the native one. `images` go to
  # target/DIR.
  check = name: { files, native ? true, dir ? "images", images ? null, inputs ? [ ] }: script:
    runCommand "check-${name}" {
      src = lib.fileset.toSource {
        root = ../..;
        fileset = lib.fileset.unions files;
      };
      nativeBuildInputs = [ nodejs ] ++ inputs;
    } ''
      cp -r $src jarvis
      chmod -R u+w jarvis
      cd jarvis
      mkdir -p target/${dir} target/wasm32-unknown-unknown/release $out
      ${lib.optionalString native "ln -s ${jarvis-run}/bin target/release"}
      ln -s ${jarvis-wasm}/*.wasm target/wasm32-unknown-unknown/release/
      ${lib.optionalString (images != null) "ln -s ${images}/* target/${dir}/"}
      ${script}
    '';

  boot = [
    ../../scripts/check-linux.sh
    ../../linux/check.txt
    ../../web/file-disks.mjs
    ../../web/jarvis.mjs
    ../../web/prompt.mjs
    ../../web/run-linux.mjs
  ];
  js = [ ../../scripts/check-js.sh ../../web ];
  page = [ ../../scripts/check-page.sh ../../linux/js/demo.txt ../../web ];
  terminal = [ ../../scripts/check-terminal.sh ../../web ];
  files = [ ../../scripts/check-files.sh ../../web ];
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
  guest = check "guest" { files = [ ../../web/jarvis.mjs ../../web/run.mjs ]; } ''
    {
      target/release/jarvis-run ${guest-programs}/*.elf
      target/release/jarvis-run --purecap ${guest-programs}/purecap-only/*.elf
      node web/run.mjs ${guest-programs}/*.elf
    } | tee $out/log
  '';

  # Compiled code against the interpreter, on random programs.
  jit = check "jit" { files = [ ../../scripts/check-jit.mjs ../../web/jarvis.mjs ]; native = false; } ''
    {
      node scripts/check-jit.mjs --tests 20000 --wasm ${jarvis-jitcheck}/*.wasm
      node scripts/check-jit.mjs --tests 1000 --refuse --wasm ${jarvis-jitcheck}/*.wasm
    } | tee $out/log
  '';

  # Both kernels to a shell and through their self-tests, native and wasm.
  linux = check "linux" { files = boot; dir = "linux"; images = linux-images; } ''
    bash scripts/check-linux.sh
    cp target/linux/*.txt $out/
  '';
  cheri = check "cheri" { files = boot; dir = "cheri"; images = cheri-images; } ''
    bash scripts/check-linux.sh cheri
    cp target/cheri/*.txt $out/
  '';

  # The programs on the disks, vim, tmux and git too, here and in a directory of the host.
  sets = check "sets" {
    files = [ ../../scripts/check-sets.sh ];
    dir = "cheri";
    images = cheri-images;
  } ''
    bash scripts/check-sets.sh
    HOST=1 bash scripts/check-sets.sh
    cp target/cheri/sets-*.txt $out/
  '';

  # gdb, natively and in Firefox.
  gdb = check "gdb" {
    files = [ ../../scripts/check-gdb.sh ];
    dir = "cheri";
    images = cheri-images;
  } ''
    bash scripts/check-gdb.sh
    cp target/cheri/gdb-*.txt $out/
  '';
  gdb-firefox = check "gdb-firefox" {
    files = [ ../../scripts/check-gdb.sh ../../web ];
    native = false;
    dir = "cheri";
    images = cheri-images;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped} TIMEOUT=1800
    bash scripts/check-gdb.sh firefox
    cp target/cheri/gdb-*.txt $out/
  '';

  # Directories of the host.
  files = check "files" { inherit files; dir = "cheri"; images = cheri-images; } ''
    bash scripts/check-files.sh
    bash scripts/check-files.sh node
    cp target/cheri/files-*.txt $out/
  '';
  # What the browser keeps, and directories that the user picks.
  store = check "store" { inherit files; native = false; dir = "cheri"; images = cheri-images; } ''
    bash scripts/check-files.sh store | tee $out/log
  '';
  home-firefox = check "home-firefox" {
    inherit files;
    dir = "cheri";
    images = cheri-images;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped}
    bash scripts/check-files.sh home | tee $out/log
  '';
  folder-chromium = check "folder-chromium" {
    inherit files;
    dir = "cheri";
    images = cheri-images;
    inputs = [ chromedriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD CHROMIUM=${lib.getExe chromium}
    # Its sandbox does not fit into this one, and it crashes without fonts.
    export CHROMIUM_FLAGS="--no-sandbox --disable-dev-shm-usage"
    export FONTCONFIG_FILE=${makeFontsConf { fontDirectories = [ dejavu_fonts ]; }}
    bash scripts/check-files.sh folder | tee $out/log
  '';
  files-firefox = check "files-firefox" {
    inherit files;
    dir = "cheri";
    images = cheri-images;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped} TIMEOUT=1800
    bash scripts/check-files.sh firefox
    cp target/cheri/files-*.txt $out/
  '';

  # JavaScript processes, under Node and in Firefox.
  js = check "js" { files = js; native = false; dir = "cheri"; images = cheri-images; } ''
    bash scripts/check-js.sh
    cp target/cheri/js-*.txt $out/
  '';
  js-firefox = check "js-firefox" {
    files = js;
    native = false;
    dir = "cheri";
    images = cheri-images;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped} TIMEOUT=1800
    bash scripts/check-js.sh firefox
    cp target/cheri/js-*.txt $out/
  '';

  # Files and commands of the page, and in Firefox the demo.
  page = check "page" { files = page; native = false; dir = "cheri"; images = cheri-images; } ''
    bash scripts/check-page.sh
    cp target/cheri/page-*.txt $out/
  '';
  page-firefox = check "page-firefox" {
    files = page;
    native = false;
    dir = "cheri";
    images = cheri-images;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped} TIMEOUT=1800
    bash scripts/check-page.sh firefox
    cp target/cheri/page-*.txt $out/
  '';

  # Keys, mouse and clipboard in the page's terminal.
  terminal-firefox = check "terminal-firefox" {
    files = terminal;
    native = false;
    dir = "cheri";
    images = cheri-images;
    inputs = [ geckodriver ];
  } ''
    ln -s ${jarvis-terminal} target/terminal
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped}
    bash scripts/check-terminal.sh --shots $out
    cp target/cheri/terminal.txt $out/
  '';

  # The page from servers that know nothing of it.
  static-firefox = check "static-firefox" {
    files = [ ../../scripts/check-static.sh ../../web ];
    native = false;
    inputs = [ geckodriver ];
  } ''
    export HOME=$PWD FIREFOX=${lib.getExe firefox-unwrapped} SITE=${jarvis-static}
    bash scripts/check-static.sh | tee $out/log
  '';
} // lib.optionalAttrs (sail-stock != null) {
  # Random programs in lockstep with the unmodified Sail model.
  sail = runCommand "check-sail" { nativeBuildInputs = [ jarvis-cosim ]; } ''
    mkdir $out
    jarvis-cosim ${sail-stock}/stock.so reset | tee $out/log
    jarvis-cosim ${sail-stock}/stock.so random --tests 5000 | tee -a $out/log
    jarvis-cosim profile.so bursts --tests 5000 | tee -a $out/log
  '';
}
