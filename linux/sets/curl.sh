# shellcheck shell=bash
# A step of scripts/build-sets.sh.

. linux/sets/gnu.sh

build_mbedtls() {
  local root=$work/mbedtls/root/usr
  # The generated files come with it, and their generators want Perl and Python.
  quiet mbedtls make -C "$work/mbedtls/library" -j"$jobs" GEN_FILES= CC="$sys/cc" AR="$bin/llvm-ar" RL="$bin/llvm-ranlib" \
    CFLAGS=-O2 static
  mkdir -p "$root"/{lib,include}
  cp "$work/mbedtls"/library/*.a "$root/lib/"
  cp -r "$work/mbedtls"/include/{mbedtls,psa} "$root/include/"
}

curl() {
  in_tree zlib
  in_tree mbedtls
  # The scripts that write its manual ask for /usr/bin/env, which a Nix build does not have.
  unpack curl
  sed -i "1s,^#!/usr/bin/env perl,#!$(type -P perl)," "$src"/curl/scripts/{cd2nroff,managen,nroff2cd}
  gnu curl --disable-shared --enable-static --with-mbedtls="$work/mbedtls/root/usr" --with-zlib="$work/zlib/root/usr" \
    --with-ca-bundle=/usr/share/ssl/cert.pem --without-libpsl --without-brotli --without-zstd --without-nghttp2 \
    --without-libidn2 --without-libssh2 --disable-ldap --disable-ares PKG_CONFIG=false
  collect curl curl
  rm "$sets/curl/bin/curl-config"
  rm -f "$OUT/man/curl/man1/curl-config.1"
  # Mozilla's certificates, as Debian and Ubuntu have them.
  unpack ca-certificates
  mkdir -p "$sets/curl/share/ssl"
  cat "$src/ca-certificates"/usr/share/ca-certificates/mozilla/*.crt >"$sets/curl/share/ssl/cert.pem"
}
