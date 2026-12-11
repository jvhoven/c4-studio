#!/usr/bin/env bash
# Writes the Homebrew cask and formula for a release into a checkout of the
# tap (https://github.com/jvhoven/homebrew-tap).
#
#   scripts/update-tap.sh VERSION DIST_DIR TAP_DIR
#
# DIST_DIR must hold C4-Studio-VERSION-macos.dmg and
# c4-VERSION-macos-universal.tar.gz, as built by scripts/package-macos.sh.
# The release job in .github/workflows/build.yml runs this, uploads those two
# files to a "c4-studio-vVERSION" release in the tap, and pushes the result.
set -euo pipefail

VERSION=${1:?usage: update-tap.sh VERSION DIST_DIR TAP_DIR}
DIST=${2:?usage: update-tap.sh VERSION DIST_DIR TAP_DIR}
TAP=${3:?usage: update-tap.sh VERSION DIST_DIR TAP_DIR}
HERE=$(cd "$(dirname "$0")/.." && pwd)

DMG="$DIST/C4-Studio-$VERSION-macos.dmg"
CLI="$DIST/c4-$VERSION-macos-universal.tar.gz"
for f in "$DMG" "$CLI"; do
    [ -f "$f" ] || { echo "missing $f" >&2; exit 1; }
done

sha() {
    if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1
    else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

render() { # template, sha256, output
    mkdir -p "$(dirname "$3")"
    sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHA256@/$2/g" "$1" > "$3"
    echo "wrote $3"
}

render "$HERE/packaging/homebrew/c4-studio.rb" "$(sha "$DMG")" "$TAP/Casks/c4-studio.rb"
render "$HERE/packaging/homebrew/c4.rb" "$(sha "$CLI")" "$TAP/Formula/c4.rb"
