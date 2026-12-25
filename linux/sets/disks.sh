# shellcheck shell=bash
# A step of scripts/build-sets.sh.

disks() {
  mkdir -p "$OUT/disks"
  for set in ${SETS:-base tools dev gdb}; do
    rm -f "$OUT/disks/$set.img"
    mkfs.erofs -T1 --all-root -U 00000000-0000-0000-0000-000000000000 --quiet \
      "$OUT/disks/$set.img" "$sets/$set/"
  done
  node scripts/split-disks.mjs "$OUT/disks"
}
