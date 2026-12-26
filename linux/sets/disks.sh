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

# The manual pages of every set, with the index that `man` and `apropos` look in.
manual() {
  local d=$sets/manual man=$sets/manual/share/man s
  rm -rf "$d"
  mkdir -p "$man"
  # Two have a page of the same name: the first of these wins, as its program does.
  for s in accounts base tools git man util-linux iproute2 curl sqlite file; do
    [ -d "$OUT/man/$s" ] || continue
    cp -RPn "$OUT/man/$s/." "$man/"
    chmod -R u+w "$man" # what Nix made is read-only
  done
  find "$man" -empty -delete
  find "$man" -name '*.gz' -exec gzip -d {} +
  "$OUT/man/makewhatis" "$man"
}

disks() {
  local set s extra with
  mkdir -p "$OUT/disks"
  for set in ${SETS:-base tools dev gdb man}; do
    extra=
    # What came later goes after what was there.
    case $set in
      base) extra=accounts ;;
      tools) extra="man util-linux iproute2 curl sqlite file" ;;
      dev) extra=sqlite-dev ;;
      man) manual; image man manual; continue ;;
    esac
    with=()
    for s in $extra; do [ ! -d "$sets/$s" ] || with+=("$s"); done
    image "$set" "$set" "${with[@]}"
  done
  node scripts/split-disks.mjs "$OUT/disks"
}
