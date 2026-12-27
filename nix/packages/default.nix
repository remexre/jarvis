# How the pieces fit together. A file here is one kind of piece, and takes no
# more of the repository than it uses, so that a change rebuilds what is below it
# and nothing else.
{ pkgs }:

let
  inherit (pkgs) lib callPackage linkFarm;
  inherit (import ../tools.nix { inherit pkgs; }) llvm-tools sail-bin;
  sources = callPackage ./sources.nix { };

  # `cc` on one C file. A copy, since the program names the file it came from.
  program = sysroot: flags: file: pkgs.runCommand (lib.removeSuffix ".c" (baseNameOf file)) { } ''
    cp ${file} ${baseNameOf file}
    ${sysroot}/cc -O2 -Wall ${flags} -o $out ${baseNameOf file}
  '';
  images = name: kernel: firmware: rootfs: more: linkFarm name ({
    "Image" = "${kernel}/Image";
    "System.map" = "${kernel}/System.map";
    "fw_dynamic.bin" = "${firmware}/fw_dynamic.bin";
    "rootfs.cpio" = "${rootfs}/rootfs.cpio";
  } // more);

  # Unpatched, with nixpkgs' clang: see scripts/build-linux.sh.
  linux = rec {
    linux-firmware = callPackage ./opensbi.nix {
      name = "linux-firmware";
      src = sources.opensbi;
      llvm = llvm-tools;
    };
    linux-kernel = callPackage ./kernel.nix {
      name = "linux-kernel-6.17";
      src = sources.linux;
      configs = [ ../../linux/jarvis.config ];
      llvm = llvm-tools;
    };
    linux-sysroot = callPackage ./sysroot-stock.nix {
      inherit (sources) musl compiler-rt;
      headers = callPackage ./headers.nix {
        name = "linux-headers-6.17";
        src = sources.linux;
      };
      llvm = llvm-tools;
    };
    linux-busybox = callPackage ./busybox.nix {
      name = "linux-busybox";
      src = sources.busybox;
      sysroot = linux-sysroot;
      llvm = llvm-tools;
    };
    linux-rootfs = callPackage ./rootfs.nix {
      name = "linux-rootfs";
      kernel-source = sources.linux;
      files = lib.fileset.toSource {
        root = ../..;
        fileset = lib.fileset.unions [ ../../linux/init ../../linux/rootfs.list ];
      };
      lists = [ "rootfs.list" ];
      programs = {
        busybox = "${linux-busybox}/busybox";
        selftest = pkgs.runCommand "selftest" { } ''
          ${llvm-tools}/bin/llvm-strip -o $out ${program linux-sysroot "" ../../linux/selftest.c}
        '';
      };
    };
    linux-images = images "linux-images" linux-kernel linux-firmware linux-rootfs { };
  };

  # Purecap, with our patches and our clang: see scripts/build-cheri.sh.
  cheri = rec {
    cheri-llvm = callPackage ./cheri-llvm.nix {
      src = sources.cheri-llvm;
      patches = [ ../../linux/cheri/llvm.patch ];
    };
    cheri-firmware = callPackage ./opensbi.nix {
      name = "cheri-firmware";
      src = sources.opensbi;
      patches = [ ../../linux/cheri/opensbi.patch ];
      llvm = cheri-llvm;
    };
    # With the drivers of /dev/js and /page, fixes for 9p, one for debuggers, and faster
    # starts of programs.
    cheri-kernel = callPackage ./kernel.nix {
      name = "cheri-kernel-7.1";
      src = sources.cheri-linux;
      patches = [
        ../../linux/cheri/linux.patch
        ../../linux/js/linux.patch
        ../../linux/js/hvc.patch
        ../../linux/files/linux.patch
        ../../linux/gdb/linux.patch
        ../../linux/cheri/exec.patch
      ];
      configs = [
        ../../linux/jarvis.config
        ../../linux/cheri/jarvis-cheri.config
        ../../linux/js/js.config
      ];
      localVersion = "+";
      llvm = cheri-llvm;
    };
    cheri-sysroot = callPackage ./sysroot-cheri.nix {
      musl = sources.cheri-musl;
      muslPatches = [ ../../linux/cheri/musl.patch ];
      compiler-rt = "${sources.cheri-llvm}/compiler-rt";
      # The driver adds no headers, so a change to it stops at the kernel.
      headers = callPackage ./headers.nix {
        name = "cheri-headers-7.1";
        src = sources.cheri-linux;
        patches = [ ../../linux/cheri/linux.patch ];
      };
      llvm = cheri-llvm;
    };
    cheri-busybox = callPackage ./busybox.nix {
      name = "cheri-busybox";
      src = sources.cheri-busybox;
      sysroot = cheri-sysroot;
      llvm = cheri-llvm;
    };
    # The guest's half of a JavaScript process, /bin/js.
    js-stub = cheri-program ../../linux/js/js.c;
    cheri-rootfs = callPackage ./rootfs.nix {
      name = "cheri-rootfs";
      kernel-source = sources.cheri-linux;
      files = lib.fileset.toSource {
        root = ../..;
        fileset = lib.fileset.unions [
          ../../linux/init
          ../../linux/rootfs.list
          ../../linux/cheri/rootfs.list
          ../../linux/js/rootfs.list
          ../../linux/js/check.sh
          ../../linux/js/pagecheck.sh
          ../../linux/files/rootfs.list
          ../../linux/files/check.sh
          ../../linux/sets/rootfs.list
          ../../linux/sets/check.sh
          ../../linux/sets/toolcheck.sh
          ../../linux/sets/usercheck.sh
          ../../linux/sets/morecheck.sh
          ../../linux/etc
          (lib.fileset.fileFilter (f: f.hasExt "js") ../../linux/js)
        ];
      };
      lists = [ "rootfs.list" "cheri/rootfs.list" "js/rootfs.list" "files/rootfs.list" "sets/rootfs.list" ];
      programs = {
        busybox = "${cheri-busybox}/busybox";
        js = js-stub;
        malloctest = cheri-program ../../linux/cheri/malloctest.c;
        page = cheri-program ../../linux/js/page.c;
        abitest = cheri-program ../../linux/cheri/abitest.c;
        filetest = cheri-program ../../linux/files/filetest.c;
        bench = cheri-program ../../linux/js/bench.c;
        layout = cheri-program ../../linux/cheri/layout.c;
        replay = cheri-program ../../linux/js/replay.c;
        selftest = cheri-program ../../linux/selftest.c;
      };
    };
    cheri-images = cheri-with { profile = "${cheri-profile}/profile"; };
    cheri-with = more: images "cheri-images" cheri-kernel cheri-firmware cheri-rootfs ({
      disks = sets.cheri-disks;
    } // more);
    # Of what runs in those: see scripts/build-profile.sh.
    cheri-profile = callPackage ./profile.nix {
      inherit (jarvis) jarvis-run;
      images = cheri-with { };
    };
    # Programs that run in the guest from disks: see scripts/build-sets.sh.
    sets = callPackage ./sets.nix {
      llvm = cheri-llvm;
      sysroot = cheri-sysroot;
      llvm-source = sources.guest-llvm;
      gdb-source = sources.guest-gdb;
    };
    cheri-program = program cheri-sysroot "-Wno-cheri-capability-misuse";
  };

  rust = callPackage ./rust.nix { };
  jarvis = rec {
    jarvis-run = rust {
      name = "jarvis-run";
      crates = [ "9p" "core" "run" ];
    };
    jarvis-cosim = rust {
      name = "jarvis-cosim";
      crates = [ "core" "cosim" ];
      files = [ ../../crates/cosim/sail/rv32y.json ];
    };
    jarvis-wasm = rust {
      name = "jarvis-wasm";
      crates = [ "core" "wasm" ];
      cargoFlags = "-p jarvis-wasm --target wasm32-unknown-unknown";
      installPhase = "install -Dm644 target/wasm32-unknown-unknown/release/jarvis_wasm.wasm -t $out";
      dontFixup = true;
    };
    # The random programs of the `jit` check.
    jarvis-jitcheck = rust {
      name = "jarvis-jitcheck";
      crates = [ "core" "jitcheck" ];
      files = [ ../../crates/cosim/src ../../crates/wasm/src/jit.rs ];
      cargoFlags = "-p jarvis-jitcheck --target wasm32-unknown-unknown";
      installPhase = "install -Dm644 target/wasm32-unknown-unknown/release/jarvis_jitcheck.wasm -t $out";
      dontFixup = true;
    };
    # Ghostty and Iosevka, for the page.
    jarvis-terminal = callPackage ./terminal.nix { inherit sources; };
    jarvis-web = callPackage ./web.nix {
      inherit jarvis-run jarvis-terminal jarvis-wasm;
      inherit (cheri) cheri-images;
    };
    # The page for any other web server.
    jarvis-static = callPackage ./static.nix {
      inherit jarvis-terminal jarvis-wasm;
      inherit (cheri) cheri-images;
    };
    # The bare-metal test programs in guest/.
    guest-programs = callPackage ./guest.nix {
      inherit llvm-tools;
      inherit (cheri) cheri-llvm;
    };
  };

  # The Sail compiler that we use is a binary for x86-64.
  sail = lib.optionalAttrs pkgs.stdenv.hostPlatform.isx86_64 (
    lib.mapAttrs' (model: patches: lib.nameValuePair "sail-${model}" (callPackage ./sail.nix {
      src = sources.sail-riscv;
      sail = sail-bin;
      inherit model patches;
    })) rec {
      stock = [ ];
      profile = [ ../../crates/cosim/sail/no-zylg.patch ../../crates/cosim/sail/follow-draft.patch ];
      purecap = profile ++ [ ../../crates/cosim/sail/no-zyhybrid.patch ];
    });

  packages = linux // removeAttrs cheri [ "cheri-program" "cheri-with" "sets" ] //
    lib.filterAttrs (_: lib.isDerivation) cheri.sets // jarvis // sail;
  checks = lib.filterAttrs (_: lib.isDerivation) (callPackage ./checks.nix {
    inherit rust;
    inherit (linux) linux-images;
    inherit (cheri) cheri-images;
    inherit (jarvis) jarvis-run jarvis-static jarvis-terminal jarvis-wasm jarvis-jitcheck jarvis-cosim guest-programs;
    sail-stock = sail.sail-stock or null;
  });
  pgo = what: clang: callPackage ./pgo.nix {
    inherit rust what clang;
    inherit (cheri) cheri-images cheri-llvm;
    musl = sources.cheri-musl;
  };
in
packages // {
  # What linux/sets/llvm.prof.xz and then llvm.order.xz are copies of, for when the guest's clang
  # has changed: see scripts/build-pgo.sh. The first compiles it once more.
  guest-llvm-prof = pgo "prof" cheri.sets.guest-llvm.for-pgo;
  guest-llvm-order = pgo "order" cheri.sets.guest-llvm;
  # Everything but the tests, and the tests. Each piece is a link in the result.
  all = linkFarm "jarvis" packages;
  checks = linkFarm "jarvis-checks" checks // checks // { each = checks; };
}
