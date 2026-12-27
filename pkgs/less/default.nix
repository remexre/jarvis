{ mkPackage, ubuntu, ncurses }:

mkPackage {
  pname = "less";
  version = "590";
  src = ubuntu "main/l/less/less_590.orig.tar.gz"
    "6aadf54be8bf57d0e2999a3c5d67b1de63808bb90deb8f77b028eafae3a08e10";
  libraries = [ ncurses ];
}
