#!/usr/bin/env bash
# Builds SonicView.app (universal: Apple Silicon + Intel) plus a .dmg and .zip
# (adapted from Magpie's). The zip's name is a contract with the in-app
# updater (crates/core/src/update.rs). Run on macOS:
#   ./scripts/bundle-macos.sh [version]
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION="${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}"
OUT=dist
APP="$OUT/SonicView.app"

rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
for t in aarch64-apple-darwin x86_64-apple-darwin; do
    MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --locked --target "$t" -p sonicview
done

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/sonicview" \
    target/aarch64-apple-darwin/release/sonicview target/x86_64-apple-darwin/release/sonicview
sed "s/__VERSION__/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"

# Icon: 1024px PNG -> .iconset -> .icns
ICONSET="$OUT/sonicview.iconset"
rm -rf "$ICONSET" && mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
    sips -z $s $s packaging/linux/icon-1024.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
    sips -z $((s * 2)) $((s * 2)) packaging/linux/icon-1024.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/sonicview.icns"
cp THIRD-PARTY-LICENSES.txt LICENSE "$APP/Contents/Resources/"
rm -rf "$ICONSET"

# Ad-hoc signature so Apple Silicon will run it.
codesign --force --deep --sign - "$APP"

(cd "$OUT" && rm -f SonicView-macos-universal.zip && ditto -c -k --keepParent SonicView.app SonicView-macos-universal.zip)

STAGE="$OUT/dmg"
rm -rf "$STAGE" && mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$OUT/SonicView-macos-universal.dmg"
# hdiutil's own guess at the image's size can come out too small ("No
# space left on device", 0.3.5): give it the folder's size plus room.
SIZE_MB=$(( $(du -sm "$STAGE" | cut -f1) * 3 / 2 + 32 ))
hdiutil create -volname "SonicView" -srcfolder "$STAGE" -size "${SIZE_MB}m" -fs HFS+ -ov -format UDZO "$OUT/SonicView-macos-universal.dmg" >/dev/null
rm -rf "$STAGE"
echo "Built $OUT/SonicView-macos-universal.dmg and .zip (v$VERSION)"
