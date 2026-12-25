# An initramfs from lists for the kernel's gen_init_cpio. In a list, linux/ is
# the directory of that name here, and ${OUT}/NAME is programs.NAME.
{ lib, stdenv, linkFarm, name, kernel-source, files, lists, programs }:

stdenv.mkDerivation {
  inherit name;
  src = kernel-source;
  # The tool is one file of a large tree.
  unpackPhase = ''
    if [ -d $src ]; then cp $src/usr/gen_init_cpio.c .
    else tar -xf $src --strip-components=2 --wildcards '*/usr/gen_init_cpio.c'; fi
  '';
  buildPhase = ''
    cc -O2 -o gen_init_cpio gen_init_cpio.c
    ln -s ${files}/linux .
    mkdir $out
    cat ${lib.concatMapStringsSep " " (l: "linux/${l}") lists} >list
    OUT=${linkFarm "${name}-programs" programs} ./gen_init_cpio -t 1 list >$out/rootfs.cpio
  '';
  dontInstall = true;
  dontFixup = true;
}
