#!/usr/bin/env bash
# Makes target/terminal, which web/jarvis/term.js loads, from pinned sources:
#
#   ghostty-vt.wasm        Ghostty's terminal, as Ghostty releases it
#   ghostty-web.js         Coder's ghostty-web + scripts/ghostty-web.patch, which draws
#                          it, in one file
#   iosevka-term-*.woff2   Iosevka Term in pieces, and their CSS
#   LICENSE-*              theirs
#
# Needs: esbuild, patch, and Python with fontTools and Brotli. The Nix shell has them.
# The sources are downloaded unless GHOSTTY_WEB (the source tree), GHOSTTY_NPM (the
# npm package, for its copy of the wasm) and IOSEVKA (the four faces) say where
# they are.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${OUT:-$PWD/target/terminal}
dl=$PWD/target/terminal-src
mkdir -p "$out"

ghostty_web=f027daf0840c4907efc66495dac9cc87b0ac159e
ghostty_npm=0.4.0-next.66.gf027daf
ghostty_npm_sha256=1f4a2dd1b3d330fb8c4cadcea751ed1c3a37d8c5aca8868020dfd6ff115df822
# libghostty-vt 1.1.0, by the hash that ghostty-web has for Ghostty's own release
ghostty_vt_sha256=88a0576be140e0e2202b8308973f72dc4a218a0802f3223593fadcb816a2101b
iosevka=34.9.1
iosevka_sha256=c3c13b09491fe97246f18d441b87d4e5869adfbc15220c2b759e23970e9bdd2f

if [ -z "${GHOSTTY_WEB:-}" ]; then
  GHOSTTY_WEB=$dl/ghostty-web
  if [ ! -d "$GHOSTTY_WEB" ]; then git init -q "$GHOSTTY_WEB"; fi
  git -C "$GHOSTTY_WEB" fetch -q --depth 1 https://github.com/coder/ghostty-web "$ghostty_web"
  git -C "$GHOSTTY_WEB" checkout -q FETCH_HEAD
fi
# fetch FILE SHA256 URL
fetch() {
  mkdir -p "$dl"
  [ -e "$dl/$1" ] || curl -fL --no-progress-meter "$3" -o "$dl/$1"
  echo "$2  $dl/$1" | sha256sum --check --quiet
}
if [ -z "${GHOSTTY_NPM:-}" ]; then
  GHOSTTY_NPM=$dl/npm
  fetch ghostty-web.tgz "$ghostty_npm_sha256" \
    "https://registry.npmjs.org/ghostty-web/-/ghostty-web-$ghostty_npm.tgz"
  mkdir -p "$GHOSTTY_NPM"
  tar -xzf "$dl/ghostty-web.tgz" --strip-components=1 -C "$GHOSTTY_NPM"
fi
if [ -z "${IOSEVKA:-}" ]; then
  IOSEVKA=$dl/iosevka
  fetch iosevka.zip "$iosevka_sha256" \
    "https://github.com/be5invis/Iosevka/releases/download/v$iosevka/PkgWebFont-Unhinted-IosevkaTerm-$iosevka.zip"
  python3 - "$dl/iosevka.zip" "$IOSEVKA" <<'PY'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    for face in "Regular", "Bold", "Italic", "BoldItalic":
        name = f"IosevkaTerm-{face}.woff2"
        info = z.getinfo(f"WOFF2-Unhinted/{name}")
        info.filename = name
        z.extract(info, sys.argv[2])
PY
fi

echo "$ghostty_vt_sha256  $GHOSTTY_NPM/ghostty-vt.wasm" | sha256sum --check --quiet
install -m644 "$GHOSTTY_NPM/ghostty-vt.wasm" "$out/"
install -m644 "$GHOSTTY_WEB/LICENSE" "$out/LICENSE-ghostty-web"
install -m644 "$GHOSTTY_WEB/LICENSE-Ghostty" "$out/LICENSE-ghostty"
# A copy, since the source may be read-only.
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
cp -r "$GHOSTTY_WEB/lib" "$GHOSTTY_WEB/package.json" "$work/"
chmod -R u+w "$work"
patch -s -d "$work" -p1 <scripts/ghostty-web.patch
esbuild "$work/lib/index.ts" --bundle --minify --format=esm --target=es2022 \
  --log-level=warning --outfile="$out/ghostty-web.js"
python3 scripts/split-font.py "$out" "$IOSEVKA"
