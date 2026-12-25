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
  release = url: sha256:
    pinned ../../scripts/build-linux.sh sha256 (fetchurl { inherit url sha256; });
  ubuntu = path: release "http://archive.ubuntu.com/ubuntu/pool/${path}";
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
  cheri-linux = build-cheri "linux" "1acbb0573a75ca3ad89af618057053cb80daf691"
    "sha256-5gA5YsEznc+zLF1qLpaLvtkKkHJgc7zINqiyDk0I6us=" { };
  cheri-musl = build-cheri "musl" "38bf75bb2efd4756d4c5295a98e62de0bd963390"
    "sha256-/BjlLEzF4TXyXWvb4KMgAZlYznIF6TPWM8D1h5wj7Cg=" { };
  cheri-busybox = build-cheri "busybox" "33383d196512cb40d8fe4a3bda8793651b5647dc"
    "sha256-X/x5aljU+OGiu4vrqef9GKtM6dEtQBATRRho+SAlg5o=" { };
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
}
