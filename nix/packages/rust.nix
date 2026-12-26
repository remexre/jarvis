# One of the workspace's programs, from the crates it needs and no others, so
# that a change to one crate leaves the packages without it alone. There are no
# dependencies to fetch.
{ lib, stdenv, cargo, rustc, lld }:

{ name, crates, files ? [ ], cargoFlags ? "-p ${name}", ... }@args:

let
  crate = c: [
    (../../crates + "/${c}/Cargo.toml")
    (../../crates + "/${c}/src")
    (lib.fileset.maybeMissing (../../crates + "/${c}/build.rs"))
  ];
in
stdenv.mkDerivation ({
  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.unions (
      [ ../../Cargo.toml ../../Cargo.lock ] ++ lib.concatMap crate crates ++ files);
  };
  nativeBuildInputs = [ cargo rustc lld ]; # lld is for wasm
  # Cargo wants every member that the workspace lists.
  postPatch = ''
    sed -i 's|^members = .*|members = [${lib.concatMapStringsSep ", " (c: ''"crates/${c}"'') crates}]|' Cargo.toml
  '';
  CARGO_HOME = "/build/cargo";
  buildPhase = "cargo build --offline --release ${cargoFlags}";
  installPhase = "install -D target/release/${name} -t $out/bin";
  meta.mainProgram = name;
} // removeAttrs args [ "crates" "files" "cargoFlags" ])
