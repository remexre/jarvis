{ mkPackage, ubuntu, stdenv }:

let
  source = {
    pname = "file";
    version = "5.46";
    src = ubuntu "main/f/file/file_5.46.orig.tar.gz"
      "c9cc77c7c560c543135edc555af609d5619dbef011997e988ce40a3d75d86088";
  };
  flags = map (l: "--disable-${l}") [ "shared" "zlib" "bzlib" "xzlib" "zstdlib" "lzlib" "lrziplib" "libseccomp" ];
  # What it knows of files is compiled by a `file` of the same version that runs here.
  here = stdenv.mkDerivation (source // {
    configureFlags = flags;
    dontDisableStatic = true;
    enableParallelBuilding = true;
  });
in
mkPackage (source // {
  nativeBuildInputs = [ here ];
  configureFlags = flags ++ [ "--datadir=/usr/share" ];
  keep = [ "bin" "share/misc/magic.mgc" ];
})
