# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

file() {
  # What it knows of files is compiled by a `file` of the same version that runs here.
  unpack file
  local here=$work/file-here want
  want=$(cat "$src/file/.ok")
  if [ "$(cat "$here/.ok" 2>/dev/null)" != "$want" ]; then
    rm -rf "$here"
    mkdir -p "$here"
    quiet file-here env -C "$here" "$src/file/configure" --disable-shared --disable-zlib --disable-bzlib \
      --disable-xzlib --disable-zstdlib --disable-lzlib --disable-lrziplib --disable-libseccomp CFLAGS=-O1
    quiet file-here make -C "$here" -j"$jobs"
    echo "$want" >"$here/.ok"
  fi
  PATH=$here/src:$PATH gnu file --disable-shared --disable-zlib --disable-bzlib --disable-xzlib \
    --disable-zstdlib --disable-lzlib --disable-lrziplib --disable-libseccomp --datadir=/usr/share
  collect file file
  install -Dm644 "$work/file/root/usr/share/misc/magic.mgc" -t "$sets/file/share/misc"
}
