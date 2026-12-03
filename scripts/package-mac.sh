#!/bin/bash
# Builds dist/Tenon.app and dist/Tenon-VERSION-arm64.dmg
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/build-occt.sh
(cd ui && npm ci --silent --no-audit --no-fund && npm run --silent build)
cargo build --release -p tenon
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
APP=dist/Tenon.app
rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/tenon "$APP/Contents/MacOS/tenon"
cp packaging/Tenon.icns "$APP/Contents/Resources/"
cp -R addons "$APP/Contents/Resources/addons"
cp LICENSE "$APP/Contents/Resources/"
sed "s/@VERSION@/$V/g" packaging/Info.plist > "$APP/Contents/Info.plist"
# without a paid certificate the signature is only good for this computer: see README, "Opening it the first time"
codesign --force --deep --sign "${CODESIGN_IDENTITY:--}" ${CODESIGN_IDENTITY:+--options runtime --timestamp} "$APP"
DMG="dist/Tenon-$V-$(uname -m).dmg"; rm -f "$DMG"
T=$(mktemp -d); cp -R "$APP" "$T/"; ln -s /Applications "$T/Applications"
hdiutil create -quiet -volname Tenon -srcfolder "$T" -format ULFO "$DMG"; rm -rf "$T"
du -sh "$APP" "$DMG"
