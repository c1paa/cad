#!/bin/bash
# Builds dist/Tenon.app and dist/Tenon-VERSION-arm64.dmg
set -euo pipefail
cd "$(dirname "$0")/.."
# everything that could be missing is said before the long work begins
miss=""
for t in cmake cargo node npm; do command -v $t >/dev/null || miss="$miss $t"; done
[ -z "$miss" ] || { echo "Missing:$miss. Install them first, see README, \"Install\"."; exit 1; }
# rustup takes the compiler named in rust-toolchain.toml; another one may not build Tenon
want=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
if command -v rustup >/dev/null; then
  rustup toolchain install "$want" --profile minimal >/dev/null 2>&1 || rustup show >/dev/null
elif ! rustc --version | grep -q " $want "; then
  echo "Note: Tenon is built with Rust $want, this computer has $(rustc --version | cut -d' ' -f2). Other versions"
  echo "are not tried. Install Rust from https://rustup.rs to get the right version by itself."
fi
[ "$(uname -m)" = arm64 ] || echo "Note: only tried on Macs with Apple silicon."
free=$(df -g . | awk 'NR==2 {print $4}')
need=6; [ -f "${TENON_OCCT_DIR:-${TENON_BUILD_CACHE:-$HOME/Library/Caches/tenon-build}/occt}/lib/libTKernel.a" ] || need=14
[ "$free" -ge "$need" ] || { echo "Only $free GB are free on this disk, the build needs about $need GB."; exit 1; }
# compilers run side by side: leave 3 GB of memory for each, so that macOS does not kill one of them
mem=$(($(sysctl -n hw.memsize) / 1073741824)); jobs=$((mem / 3)); cpu=$(sysctl -n hw.ncpu)
[ "$jobs" -ge 1 ] || jobs=1; [ "$jobs" -lt "$cpu" ] || jobs=$cpu; [ -z "${JOBS:-}" ] || jobs=$JOBS
mkdir -p dist; LOG=dist/build.log
{ date; sw_vers -productVersion; rustc --version; echo "memory $mem GB, free disk $free GB, $jobs jobs"; } > "$LOG"
# OBJC2_PATCHED=1: objc2 crates from github.com/c1paa/objc2-patched, whose feature names lack the forbidden word. The patch
# rewrites three entries of Cargo.lock; the original is put back at the end so that git sees no change.
PATCH=""
if [ -n "${OBJC2_PATCHED:-}" ]; then
  PATCH="--config scripts/objc2-patched.toml"; cp Cargo.lock dist/Cargo.lock.orig
  echo "Building with the patched objc2 crates (OBJC2_PATCHED)" | tee -a "$LOG"
fi
trap 'c=$?; [ ! -f dist/Cargo.lock.orig ] || mv dist/Cargo.lock.orig Cargo.lock; [ $c = 0 ] || { echo; echo "The build stopped. The last lines of $LOG:"; tail -c 1500 "$LOG"; df -h . | tail -1; echo "Please send the file $LOG to the author."; }' EXIT
scripts/build-occt.sh
(cd ui && npm ci --silent --no-audit --no-fund && npm run --silent build)
# NO_WINDOW=1 builds without the window (no WebKit/AppKit bindings): the interface opens in the browser instead.
# For Macs whose management software kills programs with "Opera" in their command line (NSPrintOperation).
FEAT=""; [ -z "${NO_WINDOW:-}" ] || { FEAT="--no-default-features"; echo "Building without the window (NO_WINDOW)" | tee -a "$LOG"; }
# when the system still runs out of memory it kills a compiler (SIGKILL); what is done stays, so go on with fewer at once
if ! cargo build $PATCH --release -p tenon $FEAT -j "$jobs" 2>&1 | tee -a "$LOG"; then
  grep -q "SIGKILL" "$LOG" || exit 1
  echo "A compiler was killed (SIGKILL), maybe for lack of memory. Going on with 2 at a time…" | tee -a "$LOG"
  if ! cargo build $PATCH --release -p tenon $FEAT -j 2 2>&1 | tee -a "$LOG"; then
    [ "$(grep -c SIGKILL "$LOG")" -ge 2 ] || exit 1
    echo "Again. Going on with one at a time; close other programs if you can…" | tee -a "$LOG"
    if ! cargo build $PATCH --release -p tenon $FEAT -j 1 2>&1 | tee -a "$LOG"; then
      # one compiler of a few hundred MB does not run out of memory: something else kills it. Management agents on
      # school or company Macs kill every process whose command line contains a forbidden word, e.g. "Opera", which
      # is in the features of objc2-app-kit (NSPrintOperation) and objc2-foundation (NSOperation).
      echo "A compiler was killed again with one at a time, so it is probably not memory: another program on this Mac" | tee -a "$LOG"
      echo "kills it. If the Mac is managed by a school or company: OBJC2_PATCHED=1 scripts/package-mac.sh" | tee -a "$LOG"
      echo "If even that is killed, build without the window: NO_WINDOW=1 scripts/package-mac.sh" | tee -a "$LOG"
      exit 1
    fi
  fi
fi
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
# with an Apple Developer ID: notarized, so that it opens everywhere without warnings
if [ -n "${CODESIGN_IDENTITY:-}" ] && [ -n "${NOTARY_KEY:-}" ]; then
  codesign --sign "$CODESIGN_IDENTITY" --timestamp "$DMG"
  xcrun notarytool submit "$DMG" --key "$NOTARY_KEY" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER" --wait
  xcrun stapler staple "$DMG"
fi
du -sh "$APP" "$DMG"
