# Puts packages of nix/guest/default.nix on disks, and disks and a kernel into the directory that
# everything that runs a machine takes. docs/packages.md is the manual.
{ lib, runCommand, mandoc, host, kernel, firmware, rootfs, jarvis-run, self }:

rec {
  # An EROFS image with the files of the packages, which is on /usr in the guest, and the pieces
  # of it that a page fetches as it needs them. The packages are in this order on it: programs
  # that run at every start had better come first.
  mkDisk = name: packages: runCommand "disk-${name}" {
    nativeBuildInputs = [ host.erofs-utils host.nodejs-slim ];
    __structuredAttrs = true;
    unsafeDiscardReferences.out = true;
    inherit packages;
    first = lib.concatMap (p: p.first or [ ]) packages;
    # What runs as its owner, root, whoever starts it. Nix lets nobody make such a file, so the
    # packages say so apart.
    setuid = lib.concatMap (p: p.setuid or [ ]) packages;
  } ''
    twice=$(for p in "''${packages[@]}"; do (cd $p && find . ! -type d); done | sort | uniq -d)
    if [ -n "$twice" ]; then
      echo "These are in more than one of the packages. See to \`drop\` in one of them:"
      echo "$twice"
      exit 1
    fi
    pack() {
      tar --append --file=tar --sort=name --format=pax --pax-option=delete=atime,delete=ctime \
        --owner=0 --group=0 --numeric-owner --mtime=@1 --mode=u+w "$@"
    }
    done=()
    add() { # from which list, with which mode
      local f p
      for f in "''${@:2}"; do
        for p in "''${packages[@]}"; do [ ! -e "$p/$f" ] || pack $1 -C "$p" "./$f"; done
        done+=("--exclude=./$f")
      done
    }
    add --no-recursion "''${first[@]}"
    add --mode=4755 "''${setuid[@]}"
    for p in "''${packages[@]}"; do pack "''${done[@]}" -C "$p" .; done
    mkdir $out
    mkfs.erofs -T1 -U 00000000-0000-0000-0000-000000000000 --quiet --tar=f --sort=none $out/${name}.img tar
    node ${../../scripts/split-disks.mjs} $out
  '';

  # A package with the manual pages of others and the index that `man` and `apropos` look in.
  mkManual = packages: runCommand "manual" { } ''
    man=$out/share/man
    mkdir -p $man
    for d in ${toString (map (p: "${p.man}/share/man") (lib.filter (p: p ? man) packages))}; do
      cp -RPn $d/. $man/
      chmod -R u+w $man
    done
    find $man -empty -delete
    find $man -name '*.gz' -exec gzip -d {} +
    ${mandoc.host}/bin/makewhatis $man
  '';

  # Everything that a machine boots from. `disks` gets all of this and returns a list of
  # packages, or a disk, for each name. A name that sorts first is first in PATH, so to say: its
  # files hide those of others. There can be eight.
  mkImages =
    {
      name ? "images",
      disks ? p: p.sets,
      kernel ? self.kernel, firmware ? self.firmware, rootfs ? self.rootfs,
      # What to type at the guest to find out what programs mostly run, which pages compile first
      # then: docs/speed.md. Programs that are not there do no harm. null is for none.
      profile ? ../../linux/profile.txt,
    }:
    let
      made = lib.mapAttrs (n: d: if lib.isDerivation d then d else mkDisk n d) (disks self);
      images = profile: runCommand name {
        nativeBuildInputs = [ host.jq ];
        passthru.disks = made;
      } ''
        mkdir -p $out/disks
        ln -s ${kernel}/{Image,System.map} ${firmware}/fw_dynamic.bin ${rootfs}/rootfs.cpio $out/
        for d in ${toString (lib.attrValues made)}; do
          for f in $d/*.img $d/*.gz; do ln -sf $f $out/disks/; done
          cat $d/index.json
        done | jq -cs 'add // {}' >index.json
        mv index.json $out/disks/
        ${lib.optionalString (profile != null) "ln -s ${profile}/profile $out/"}
      '';
    in
    assert lib.assertMsg (lib.length (lib.attrNames made) <= 8) "a machine has at most eight disks";
    images (if profile == null then null else mkProfile { images = images null; script = profile; });

  # What the lines of `script` mostly run, for pages to compile that first.
  mkProfile = { images, script }: runCommand "profile" { } ''
    mkdir $out
    DIR=${images} JARVIS_RUN=${lib.getExe jarvis-run} SCRIPT=${script} bash ${../../scripts/build-profile.sh} $out/profile
  '';
}
