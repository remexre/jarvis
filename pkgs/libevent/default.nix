{ mkPackage, ubuntu }:

mkPackage {
  pname = "libevent";
  version = "2.1.12";
  src = ubuntu "main/libe/libevent/libevent_2.1.12-stable.orig.tar.gz"
    "92e6de1be9ec176428fd2367677e61ceffc2ee1cb119035037a27d346b0403bb";
  configureFlags = [
    "--disable-shared" "--disable-openssl" "--disable-samples" "--disable-libevent-regress" "--disable-debug-mode"
  ];
  outputs = [ "out" ];
  keep = [ "include" "lib" ];
  drop = [ "lib/!(*.a)" ];
}
