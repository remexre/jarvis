# doas. `persist` in doas.conf keeps its notes in /run/doas.
{ mkPackage, ubuntu, target, stdenv, bison }:

mkPackage {
  pname = "opendoas";
  version = "6.8.2";
  src = ubuntu "universe/o/opendoas/opendoas_6.8.2.orig.tar.xz"
    "6192dedbbf66d8e9437c982864ce473ab662b7262a9fadf488cced12e830a466";
  nativeBuildInputs = [ bison ];
  gnu = false;
  configureFlags = [
    "--build=${stdenv.buildPlatform.config}" "--host=${target}" "--prefix=/usr"
    "--without-pam" "--with-shadow" "--with-timestamp"
  ];
  preBuild = ''makeFlagsArray+=("CC=$CC" "YACC=bison -y")'';
  installPhase = ''
    install -D doas -t $root/usr/bin
    install -Dm644 doas.1 -t $root/usr/share/man/man1
    install -Dm644 doas.conf.5 -t $root/usr/share/man/man5
  '';
  passthru.setuid = [ "bin/doas" ];
}
