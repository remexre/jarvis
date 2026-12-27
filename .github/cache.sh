#!/usr/bin/env bash
# What CI does with the binary cache $CACHE:
#   cache.sh build NAME...   builds packages of the flake that it does not have, and pushes and
#                            pins them, so that they stay when it is full
#   cache.sh push            pushes every package and check that has been built here
# Only results go there, with what they need to run: no sources, and nothing that was used on the
# way, such as the patched trees of LLVM.
set -euo pipefail
system=x86_64-linux
push() {
  if [ -n "${CACHIX_AUTH_TOKEN:-}" ]; then cachix push "$CACHE" "$@"
  else echo "without CACHIX_AUTH_TOKEN, this is not kept: $*"; fi
}
case $1 in
  build)
    shift
    for name; do
      out=$(nix eval --raw ".#packages.$system.$name.outPath")
      if nix path-info --store "https://$CACHE.cachix.org" "$out" 2>/dev/null; then continue; fi
      nix build -L --no-link ".#packages.$system.$name"
      push "$out"
      [ -z "${CACHIX_AUTH_TOKEN:-}" ] || cachix pin "$CACHE" "$name" "$out" --keep-revisions 1 || echo "not pinned: $name"
    done ;;
  push)
    here=()
    for set in packages checks; do
      while read -r out; do [ ! -e "$out" ] || here+=("$out"); done < <(
        nix eval --json ".#$set.$system" --apply 'builtins.mapAttrs (_: p: p.outPath)' | jq -r '.[]')
    done
    [ ${#here[@]} = 0 ] || push "${here[@]}" ;;
esac
