# The upstream sources, by hash. The build scripts pin the same ones, and
# evaluation fails if they do not.
{ lib, fetchFromGitHub, fetchurl }:

let
  pinned = script: pin: value:
    lib.throwIfNot (lib.hasInfix pin (builtins.readFile script))
      "${toString script} does not have ${pin}, which nix/packages/sources.nix pins" value;

  # A commit of one of the CHERI Alliance's trees.
  cheri = script: repo: rev: hash: extra:
    pinned script rev (fetchFromGitHub ({
      name = "cheri-${repo}-${builtins.substring 0 7 rev}";
      owner = "CHERI-Alliance";
      inherit repo rev hash;
    } // extra));
  build-cheri = cheri ../../scripts/build-cheri.sh;

  # A release, which build-linux.sh gets from the same place.
  releaseFor = script: url: sha256: pinned script sha256 (fetchurl { inherit url sha256; });
  release = releaseFor ../../scripts/build-linux.sh;
  ubuntu = path: release "http://archive.ubuntu.com/ubuntu/pool/${path}";
  build-terminal = ../../scripts/build-terminal.sh;
  ghostty-web-rev = "f027daf0840c4907efc66495dac9cc87b0ac159e";
in
{
  cheri-llvm = build-cheri "llvm-project" "e439afcfca6fad6f02bc59dc736c52e29152e951"
    "sha256-BIz/TIRErPrPnL3PKURFFHdaMMWY4E7VdSAJvqCpLzM="
    {
      # Two gigabytes, most of it tests and projects that we don't build.
      postFetch = ''
        cd $out
        for d in *; do
          case $d in
            clang | cmake | compiler-rt | libunwind | lld | llvm | third-party | *.TXT) ;;
            *) rm -r "$d" ;;
          esac
        done
        rm -r {clang,compiler-rt,lld,llvm}/test {clang,lld,llvm}/unittests
      '';
    };
  # The same commit with more of its projects, for scripts/build-sets.sh. Apart, so
  # that cheri-llvm does not depend on them.
  guest-llvm = build-cheri "llvm-project" "e439afcfca6fad6f02bc59dc736c52e29152e951"
    "sha256-h+1Ft6jRYV9V3oz7nNW9Obqd4Ohl+h4wIsshlPfV9ps="
    {
      name = "guest-llvm-project-e439afc";
      postFetch = ''
        cd $out
        for d in *; do
          case $d in
            clang | cmake | compiler-rt | libc | libcxx | libcxxabi | libunwind | lld | llvm | \
              runtimes | third-party | *.TXT) ;;
            *) rm -r "$d" ;;
          esac
        done
        rm -r {clang,compiler-rt,libc,libcxx,libcxxabi,libunwind,lld,llvm}/test {clang,lld,llvm}/unittests
      '';
    };
  cheri-linux = build-cheri "linux" "1acbb0573a75ca3ad89af618057053cb80daf691"
    "sha256-5gA5YsEznc+zLF1qLpaLvtkKkHJgc7zINqiyDk0I6us=" { };
  cheri-musl = build-cheri "musl" "38bf75bb2efd4756d4c5295a98e62de0bd963390"
    "sha256-/BjlLEzF4TXyXWvb4KMgAZlYznIF6TPWM8D1h5wj7Cg=" { };
  cheri-busybox = build-cheri "busybox" "33383d196512cb40d8fe4a3bda8793651b5647dc"
    "sha256-X/x5aljU+OGiu4vrqef9GKtM6dEtQBATRRho+SAlg5o=" { };
  # gdb without the rest of binutils, for the guest.
  guest-gdb = cheri ../../linux/sets/gdb.sh "gdb" "84174c23d9efe48e69c7aefb2b0c9a3250ceec4b"
    "sha256-exCE+EOecYn/TaJF/XyEZecYcaA00NphwUX71RJ+SQI="
    {
      postFetch = ''
        cd $out
        rm -r binutils elfcpp gas gold gprof gprofng ld sim {bfd,gdb}/po {gdb,libctf,libiberty}/testsuite
      '';
    };
  sail-riscv = cheri ../../scripts/build-sail.sh "sail-riscv" "f76bb1985d22a779e1131002617d06ddb9cbee3b"
    "sha256-hwHoNaw9vxJy193n97vSXvikKYcGhY8clNfuAzDPIwg=" { };

  opensbi = ubuntu "main/o/opensbi/opensbi_1.7.orig.tar.gz"
    "2cf856a4e5e2e052948ddb54ba48232b1f698b7f52e0374fc7d17d51e8c8f7ce";
  linux = ubuntu "main/l/linux/linux_6.17.0.orig.tar.gz"
    "a5623ec5af79da8807e1467e43a1888461c7a445fb1e17533fe45f0fdf4394e3";
  musl = ubuntu "universe/m/musl/musl_1.2.5.orig.tar.gz"
    "a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4";
  busybox = ubuntu "main/b/busybox/busybox_1.37.0.orig.tar.bz2"
    "3311dff32e746499f4df0d5df04d7eb396382d7e108bb9250e7b519b837043a4";
  compiler-rt = release
    "https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.8/compiler-rt-21.1.8.src.tar.xz"
    "dd54ae21aee1780fac59445b51ebff601ad016b31ac3a7de3b21126fd3ccb229";

  # The terminal of the page. libghostty-vt comes in the npm package.
  ghostty-web = pinned build-terminal ghostty-web-rev (fetchFromGitHub {
    owner = "coder";
    repo = "ghostty-web";
    rev = ghostty-web-rev;
    hash = "sha256-kW8fQCCMwwaNMyestB4dCRh3lRJKBtgo12bGeieKZ3g=";
  });
  ghostty-npm = releaseFor build-terminal
    "https://registry.npmjs.org/ghostty-web/-/ghostty-web-0.4.0-next.66.gf027daf.tgz"
    "1f4a2dd1b3d330fb8c4cadcea751ed1c3a37d8c5aca8868020dfd6ff115df822";
  iosevka = releaseFor build-terminal
    "https://github.com/be5invis/Iosevka/releases/download/v34.9.1/PkgWebFont-Unhinted-IosevkaTerm-34.9.1.zip"
    "c3c13b09491fe97246f18d441b87d4e5869adfbc15220c2b759e23970e9bdd2f";
}
