{ mkPackage, ubuntu }:

mkPackage {
  pname = "shadow";
  version = "4.17.4";
  src = ubuntu "main/s/shadow/shadow_4.17.4.orig.tar.xz"
    "554801054694ff7d8a7abdf0d6ece34e2f16e111673cc01b8c9ee1278451181e";
  patches = [ ./shadow.patch ];
  configureFlags = [
    "--sysconfdir=/etc" "--disable-shared" "--without-libpam" "--without-selinux" "--without-audit"
    "--without-acl" "--without-attr" "--without-btrfs" "--without-nscd" "--without-sssd" "--without-libbsd"
    "--without-tcb" "--disable-logind" "--disable-subordinate-ids" "--with-sha-crypt" "--with-bcrypt"
    "--without-yescrypt"
  ];
  # Nix lets nobody make a file that is set-user-id. mkDisk does that.
  installFlags = [ "suidperms=755" ];
  # The pages are in the source, and its configure would make them again.
  postInstall = ''
    for s in 1 5 8; do
      mkdir -p $root/usr/share/man/man$s
      cp man/man$s/* $root/usr/share/man/man$s/
    done
  '';
  # coreutils has groups, and there is nobody to log out.
  drop = [
    "bin/groups" "sbin/logoutd"
    "share/man/man*/@(getsubids|newgidmap|newuidmap|limits|login.access|porttime|suauth|subgid|subuid|lastlog|logoutd|sulogin).*"
  ];
  # Every start runs login.
  passthru.first = [ "bin/login" ];
  passthru.setuid = map (p: "bin/${p}") [ "chage" "chfn" "chsh" "expiry" "gpasswd" "newgrp" "passwd" "su" ];
}
