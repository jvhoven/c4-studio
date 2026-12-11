#!/usr/bin/env bash
# Builds a universal (Apple silicon + Intel) "C4 Studio.app" and the `c4`
# command line tool, and packs them into dist/:
#   dist/C4-Studio-<version>-macos.dmg        the app, drag it to Applications
#   dist/c4-<version>-macos-universal.tar.gz  the `c4` command line tool
#
# Run on a Mac with Xcode installed. Used by .github/workflows/build.yml.
#
# Optional signing: set MACOS_SIGNING_IDENTITY to a "Developer ID Application"
# identity in your keychain. Without it the app is ad-hoc signed, which runs
# locally but makes Gatekeeper ask for confirmation on other Macs.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="${VERSION:-$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)}"
TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
export MACOSX_DEPLOYMENT_TARGET=12.0

# GPUI compiles its Metal shaders at build time. Since Xcode 26 the Metal
# compiler is a separate download.
if ! xcrun -sdk macosx -f metal >/dev/null 2>&1 || ! xcrun -sdk macosx metal --version >/dev/null 2>&1; then
    echo "Installing the Metal toolchain..."
    xcodebuild -downloadComponent MetalToolchain
fi

for t in "${TARGETS[@]}"; do
    rustup target add "$t" >/dev/null
    cargo build --release --locked --target "$t" -p c4studio -p c4-cli
done

DIST=dist
STAGE="$DIST/stage"
APP="$STAGE/C4 Studio.app"
rm -rf "$STAGE"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$DIST"

lipo -create -output "$APP/Contents/MacOS/c4studio" \
    target/aarch64-apple-darwin/release/c4studio target/x86_64-apple-darwin/release/c4studio
mkdir -p "$STAGE/cli"
lipo -create -output "$STAGE/cli/c4" \
    target/aarch64-apple-darwin/release/c4 target/x86_64-apple-darwin/release/c4

sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
cp packaging/macos/AppIcon.icns "$APP/Contents/Resources/"
cp assets/fonts/LICENSE-Inter.txt LICENSE "$APP/Contents/Resources/"

IDENTITY="${MACOS_SIGNING_IDENTITY:--}"
if [ "$IDENTITY" = "-" ]; then
    SIGN_FLAGS=(--force --sign -)
else
    SIGN_FLAGS=(--force --timestamp --options runtime --sign "$IDENTITY")
fi
codesign "${SIGN_FLAGS[@]}" "$STAGE/cli/c4"
codesign "${SIGN_FLAGS[@]}" "$APP"
codesign --verify --deep --strict "$APP"
lipo -info "$APP/Contents/MacOS/c4studio"

# The command line tool, with the agent skill, a README and the license.
cp README.md LICENSE "$STAGE/cli/"
mkdir -p "$STAGE/cli/skills" && cp -R .claude/skills/c4-model "$STAGE/cli/skills/"
tar -czf "$DIST/c4-$VERSION-macos-universal.tar.gz" -C "$STAGE/cli" .

# Disk image with the app and a shortcut to Applications.
DMG_ROOT="$STAGE/dmg"
mkdir -p "$DMG_ROOT"
cp -R "$APP" "$DMG_ROOT/"
ln -s /Applications "$DMG_ROOT/Applications"
DMG="$DIST/C4-Studio-$VERSION-macos.dmg"
rm -f "$DMG"
hdiutil create -volname "C4 Studio" -srcfolder "$DMG_ROOT" -fs HFS+ -format UDZO -ov "$DMG"
if [ "$IDENTITY" != "-" ]; then
    codesign --force --sign "$IDENTITY" "$DMG"
fi

rm -rf "$STAGE"
echo "Built:"
ls -lh "$DIST"
