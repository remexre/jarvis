# shellcheck shell=bash
# For the steps of scripts/build-sets.sh that build packages with configure and make.

# unpack NAME: a tarball of one of linux/sets/*sources.list, by its path in the Ubuntu
# archive's pool or its address, into $src/NAME, once, with linux/sets/NAME.patch if there
# is one.
unpack() {
  local name=$1 sum path file patch=linux/sets/$1.patch
  read -r _ sum path < <(grep -h "^$name " linux/sets/*sources.list)
  file=$OUT/dl/${path##*/}
  local want=$sum
  [ ! -e "$patch" ] || want+=" $(sha256sum <"$patch")"
  if [ "$(cat "$src/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  if [ ! -e "$file" ]; then
    case $path in https:*) ;; *) path=http://archive.ubuntu.com/ubuntu/pool/$path ;; esac
    curl -fL --no-progress-meter "$path" -o "$file.part"
    mv "$file.part" "$file"
  fi
  echo "$sum  $file" | sha256sum --check --quiet
  rm -rf "${src:?}/$name" "${work:?}/$name"
  mkdir -p "$src/$name"
  tar -C "$src/$name" --strip-components=1 --no-same-owner -xf "$file"
  [ ! -e "$patch" ] || patch -d "$src/$name" -p1 -s <"$patch"
  # Gnulib's reads whole words, past the end of the string.
  find "$src/$name" -name rawmemchr.c -exec cp linux/sets/rawmemchr.c {} \;
  # Debian leaves the manuals out of these, but not out of configure.
  case $name in
    make) no_doc make/doc; touch "$src/make/doc/make.1" ;;
    gawk) no_doc gawk/doc; no_doc gawk/awklib ;;
    gmp) no_doc gmp/doc ;;
  esac
  echo "$want" >"$src/$name/.ok"
}
no_doc() {
  mkdir -p "$src/$1"
  printf 'all install:\n' >"$src/$1/Makefile.in"
}

# gnu NAME [OPTION]...: configure, make and install a package into sets-build/NAME/root.
gnu() {
  local name=$1 want
  shift
  unpack "$name"
  want=$(cat "$sys/.ok" "$src/$name/.ok" 2>/dev/null; echo "$@"; declare -f gnu)
  if [ "$(cat "$work/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  echo "   $name"
  rm -rf "${work:?}/$name"
  mkdir -p "$work/$name"
  : >"$work/$name.log"
  # Cross compiling, configure cannot run anything. It guesses well for musl. The
  # packages use <stdckdint.h> with bool, which clang refuses, or their own. Gnulib's own
  # memchr() crashes if it is told to look past the end, as its strstr() does.
  quiet "$name" env -C "$work/$name" FORCE_UNSAFE_CONFIGURE=1 "$src/$name/configure" \
    --build=x86_64-pc-linux-gnu --host="$triple" --prefix=/usr --disable-nls \
    CC="$sys/cc" AR="$bin/llvm-ar" RANLIB="$bin/llvm-ranlib" STRIP="$bin/llvm-strip" \
    CFLAGS="-O2 -Wno-cheri-capability-misuse" ac_cv_header_stdckdint_h=no \
    gl_cv_func_memchr_works=yes "$@"
  quiet "$name" make -C "$work/$name" -j"$jobs" MAKEINFO=true
  quiet "$name" make -C "$work/$name" DESTDIR="$work/$name/root" MAKEINFO=true install
  echo "$want" >"$work/$name/.ok"
}

# in_tree NAME: runs build_NAME in a copy of the source, sets-build/NAME, once, for those
# that don't build in another directory. It installs into root/ there.
in_tree() {
  local name=$1 want
  unpack "$name"
  want=$(cat "$sys/.ok" "$src/$name/.ok" 2>/dev/null; declare -f "build_$name")
  if [ "$(cat "$work/$name/.ok" 2>/dev/null)" = "$want" ]; then return; fi
  echo "   $name"
  rm -rf "${work:?}/$name"
  cp -r "$src/$name" "$work/$name"
  rm "$work/$name/.ok"
  : >"$work/$name.log"
  "build_$name"
  echo "$want" >"$work/$name/.ok"
}
