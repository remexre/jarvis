# An initramfs from lists for the kernel's gen_init_cpio. In a list, linux/ is
# the directory of that name here, and ${OUT}/NAME is programs.NAME.
{ lib, runCommand, linkFarm, name, gen-init-cpio, files, lists, programs }:

runCommand name { nativeBuildInputs = [ gen-init-cpio ]; } ''
  ln -s ${files}/linux .
  mkdir $out
  cat ${lib.concatMapStringsSep " " (l: "linux/${l}") lists} >list
  OUT=${linkFarm "${name}-programs" programs} gen_init_cpio -t 1 list >$out/rootfs.cpio
''
