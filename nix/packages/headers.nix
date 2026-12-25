# A kernel's headers for user space, in include/.
{ stdenv, rsync, name, src, patches ? [ ] }:

stdenv.mkDerivation {
  inherit name src patches;
  nativeBuildInputs = [ rsync ];
  postPatch = "patchShebangs scripts";
  dontConfigure = true;
  buildPhase = "make ARCH=riscv O=build HOSTCC=cc INSTALL_HDR_PATH=$out headers_install";
  dontInstall = true;
  dontFixup = true;
}
