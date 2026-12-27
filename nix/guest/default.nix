# Programs for the guest: a package for each directory of pkgs/, and the function that makes
# them. docs/packages.md is the manual.
#
# In a package, the name of another one is the guest's, such as `ncurses`, and any other name
# is nixpkgs', such as `bison`. What has the same name but is to run on the building machine is in
# `host`, such as `host.ncurses`.
{
  pkgs,
  # The cross compiler, the sysroot with its `cc`, and trees of source.
  toolchain, sysroot, sources,
  # What else images are made of, and what runs them here.
  kernel, firmware, rootfs, jarvis-run,
}:

pkgs.lib.makeScope pkgs.newScope (self:
let
  inherit (pkgs) lib stdenv fetchurl runCommand;
in
{
  inherit toolchain sysroot sources kernel firmware rootfs jarvis-run;
  host = pkgs;
  target = "riscv32-unknown-linux-musl";

  inherit (self.callPackage ./images.nix { inherit self; }) mkDisk mkManual mkImages mkProfile;
  sets = import ./sets.nix self;

  # What the guest's clang and C++ libraries are made of. It differs from the cross compiler's by
  # the second patch.
  llvm-source = runCommand "guest-llvm-source" { } ''
    cp -r ${sources.guest-llvm} $out
    chmod -R u+w $out
    patch -d $out -p1 <${../../linux/cheri/llvm.patch}
    patch -d $out -p1 <${../../pkgs/llvm/llvm.patch}
  '';

  # A source of Ubuntu's, by its path in the archive's pool, and the files in one of its
  # packages, for what is in no source.
  ubuntu = path: sha256: fetchurl { url = "http://archive.ubuntu.com/ubuntu/pool/${path}"; inherit sha256; };
  ubuntu-files = path: sha256: runCommand (lib.removeSuffix ".deb" (baseNameOf path)) { nativeBuildInputs = [ pkgs.binutils-unwrapped pkgs.zstd ]; } ''
    ar p ${self.ubuntu path sha256} data.tar.zst | zstd -dc | tar --no-same-owner -xf -
    mv usr $out
  '';

  # stdenv.mkDerivation for the guest. What gets installed below /usr is `out`, with its
  # manual pages in `man`, and in `dev`, if the package has that, what programs are compiled with.
  mkPackage =
    {
      # Which directories of /usr to keep, and which files and directories in them not to, as
      # patterns for bash.
      keep ? [ "bin" "sbin" "libexec" ],
      drop ? [ ],
      # Libraries of the guest to compile and link with.
      libraries ? [ ],
      # Whether `configure` is GNU's, or like it, and gets the usual options.
      gnu ? true,
      configureFlags ? [ ], outputs ? [ "out" "man" ],
      CFLAGS ? "-O2 -Wno-cheri-capability-misuse", CPPFLAGS ? "", LDFLAGS ? "",
      postPatch ? "", passthru ? { }, env ? { }, nativeBuildInputs ? [ ], meta ? { },
      ...
    }@args:
    stdenv.mkDerivation (removeAttrs args [ "keep" "drop" "libraries" "gnu" "CFLAGS" "CPPFLAGS" "LDFLAGS" ] // {
      __structuredAttrs = true;
      inherit outputs;
      # Of these programs, no path leads into the store of the machine that builds them.
      unsafeDiscardReferences = lib.genAttrs outputs (_: true);
      nativeBuildInputs = [ ./setup-hook.sh ] ++ nativeBuildInputs;
      env = {
        GUEST_LLVM = "${toolchain}/bin";
        GUEST_SYSROOT = "${sysroot}";
        guestCFLAGS = CFLAGS;
        guestCPPFLAGS = lib.concatStringsSep " " (map (l: "-I${lib.getDev l}/include") libraries ++ [ CPPFLAGS ]);
        guestLDFLAGS = lib.concatStringsSep " " (map (l: "-L${lib.getDev l}/lib") libraries ++ [ LDFLAGS ]);
      } // env;
      # Gnulib's reads whole words, past the end of the string.
      postPatch = ''
        find . -name rawmemchr.c -exec cp ${./rawmemchr.c} {} \;
      '' + postPatch;
      configurePlatforms = [ ];
      dontAddPrefix = true;
      dontDisableStatic = true;
      setOutputFlags = false;
      # Cross compiling, configure cannot run anything. It guesses well for musl. The packages
      # use <stdckdint.h> with bool, which clang refuses, or their own. Gnulib's own memchr()
      # crashes if it is told to look past the end, as its strstr() does.
      configureFlags = lib.optionals gnu [
        "--build=${stdenv.buildPlatform.config}" "--host=${self.target}" "--prefix=/usr" "--disable-nls"
        "ac_cv_header_stdckdint_h=no" "gl_cv_func_memchr_works=yes"
      ] ++ configureFlags;
      hardeningDisable = [ "all" ]; # those are for programs that run here
      enableParallelBuilding = true;
      enableParallelInstalling = false;
      # Everything goes to $root/usr first.
      installFlags = [ "DESTDIR=$(root)" "MAKEINFO=true" ] ++ args.installFlags or [ ];
      makeFlags = args.makeFlags or [ "MAKEINFO=true" ];
      guestKeep = keep;
      guestDrop = drop;
      dontFixup = true;
      passthru = { inherit libraries; } // passthru;
      meta = { platforms = lib.platforms.linux; } // meta;
    });
} // lib.mapAttrs (name: _: self.callPackage (../../pkgs + "/${name}") { })
  (lib.filterAttrs (_: type: type == "directory") (builtins.readDir ../../pkgs)))
