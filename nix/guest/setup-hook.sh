# shellcheck shell=bash
# For packages of nix/guest/default.nix: names the tools for the guest before anything else
# happens, and at the end sorts out what has been installed.

guestEnvironment() {
  export CC=$GUEST_SYSROOT/cc AR=$GUEST_LLVM/llvm-ar RANLIB=$GUEST_LLVM/llvm-ranlib NM=$GUEST_LLVM/llvm-nm
  export STRIP=$GUEST_LLVM/llvm-strip OBJCOPY=$GUEST_LLVM/llvm-objcopy OBJDUMP=$GUEST_LLVM/llvm-objdump
  export CC_FOR_BUILD=cc CXX_FOR_BUILD=c++ BUILD_CC=cc
  export CFLAGS=$guestCFLAGS CPPFLAGS=$guestCPPFLAGS LDFLAGS=$guestLDFLAGS
  export root=$NIX_BUILD_TOP/root FORCE_UNSAFE_CONFIGURE=1 SOURCE_DATE_EPOCH=1
  mkdir -p "$root/usr"
}
prePhases+=(guestEnvironment)

guestOutputs() {
  local d f
  shopt -s nullglob extglob
  cd "$root/usr"
  # What programs are compiled with.
  if [ -n "${dev:-}" ]; then
    mkdir -p "$dev"
    for d in include lib; do [ ! -d $d ] || cp -a $d "$dev/"; done
    rm -rf "$dev"/lib/{*.la,pkgconfig,cmake}
  fi
  # Pages for users. Not those for libraries, which have no headers here.
  if [ -n "${man:-}" ]; then
    mkdir -p "$man/share/man"
    for d in share/man/man[14-8]; do cp -RP --no-preserve=mode "$d" "$man/share/man/"; done
  fi
  mkdir -p "$out"
  for d in "${guestKeep[@]}"; do
    [ -e "$d" ] || continue
    mkdir -p "$out/$(dirname "$d")"
    cp -a "$d" "$out/$d"
  done
  rm -rf "$out/share/man"
  for d in "$out" ${man:+"$man"}; do
    cd "$d"
    # The words of guestDrop are patterns.
    # shellcheck disable=SC2048,SC2086
    rm -rf ${guestDrop[*]}
  done
  for d in "$out"/{bin,sbin,libexec}; do
    [ -d "$d" ] || continue
    find "$d" -type f -print0 | while IFS= read -r -d '' f; do
      [ "$(head -c 4 "$f" | tr -d '\0')" != $'\x7fELF' ] || "$STRIP" "$f"
    done
  done
  cd "$NIX_BUILD_TOP"
}
preDistPhases+=(guestOutputs)
