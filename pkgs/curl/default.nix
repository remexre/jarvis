{ mkPackage, ubuntu, zlib, mbedtls, perl }:

mkPackage {
  pname = "curl";
  version = "8.18.0";
  src = ubuntu "main/c/curl/curl_8.18.0.orig.tar.gz"
    "e9274a5f8ab5271c0e0e6762d2fce194d5f98acc568e4ce816845b2dcc0cf88f";
  nativeBuildInputs = [ perl ];
  postPatch = "patchShebangs scripts"; # which write its manual
  configureFlags = [
    "--disable-shared" "--enable-static" "--with-mbedtls=${mbedtls}" "--with-zlib=${zlib}"
    "--with-ca-bundle=/usr/share/ssl/cert.pem" # of the package `cacert`
    "--without-libpsl" "--without-brotli" "--without-zstd" "--without-nghttp2" "--without-libidn2" "--without-libssh2"
    "--disable-ldap" "--disable-ares" "PKG_CONFIG=false"
  ];
  drop = [ "bin/curl-config" "share/man/man1/curl-config.1" ];
}
