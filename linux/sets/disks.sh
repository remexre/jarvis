# shellcheck shell=bash
# A step of scripts/build-sets.sh.

# What runs as its owner, root, whoever starts it. The files here don't say so, since Nix
# lets nobody make any that do.
setuid="chage chfn chsh doas expiry gpasswd newgrp passwd su"

# image NAME SET...: the files of the SETs as one disk, in this order. The page fetches a
# piece of 1 MiB at a time, so what comes with a set does not slow down those before it.
image() {
  local name=$1 set p some tar=$work/$1.tar
  shift
  rm -f "$tar" "$OUT/disks/$name.img"
  local pack=(tar --append --file="$tar" --sort=name --format=pax --pax-option=delete=atime,delete=ctime
    --owner=0 --group=0 --numeric-owner --mtime=@1)
  for set; do
    some=()
    # First what every start runs.
    if [ -f "$sets/$set/bin/login" ]; then
      "${pack[@]}" -C "$sets/$set" ./bin/login
      some=(--exclude=./bin/login)
    fi
    for p in $setuid; do
      [ -f "$sets/$set/bin/$p" ] || continue
      "${pack[@]}" -C "$sets/$set" --mode=4755 "./bin/$p"
      some+=("--exclude=./bin/$p")
    done
    "${pack[@]}" -C "$sets/$set" "${some[@]}" .
  done
  mkfs.erofs -T1 -U 00000000-0000-0000-0000-000000000000 --quiet --tar=f --sort=none "$OUT/disks/$name.img" "$tar"
  rm "$tar"
}

disks() {
  mkdir -p "$OUT/disks"
  for set in ${SETS:-base tools dev gdb}; do
    case $set in
      base) image base base $([ ! -d "$sets/accounts" ] || echo accounts) ;;
      *) image "$set" "$set" ;;
    esac
  done
  node scripts/split-disks.mjs "$OUT/disks"
}
