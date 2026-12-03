#!/bin/bash
# Builds dist/tenon-VERSION-linux-ARCH.tar.gz: the program, its add-ons, a desktop entry and an icon.
# Needs: cmake, cargo, node, and for the window GTK 3, WebKitGTK 4.1 and libxdo (see README, "Linux").
set -euo pipefail
cd "$(dirname "$0")/.."
miss=""
for t in cmake cargo node npm pkg-config; do command -v $t >/dev/null || miss="$miss $t"; done
[ -z "$miss" ] || { echo "Missing:$miss"; exit 1; }
pkg-config --exists webkit2gtk-4.1 gtk+-3.0 || { echo "Missing GTK 3 or WebKitGTK 4.1, e.g. sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev"; exit 1; }
mem=$(($(awk '/MemTotal/ {print $2}' /proc/meminfo) / 1048576)); jobs=$((mem / 3)); cpu=$(nproc)
[ "$jobs" -ge 1 ] || jobs=1; [ "$jobs" -lt "$cpu" ] || jobs=$cpu
mkdir -p dist
OCCT_JOBS=$jobs scripts/build-occt.sh
(cd ui && npm ci --silent --no-audit --no-fund && npm run --silent build)
cargo build --release -p tenon -j "$jobs" || { echo "Trying again with 2 compilers at a time"; cargo build --release -p tenon -j 2; }
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
N="tenon-$V-linux-$(uname -m)"; D="dist/$N"
rm -rf "$D"; mkdir -p "$D"
cp target/release/tenon LICENSE "$D/"; cp -R addons "$D/addons"; cp packaging/icon.png "$D/tenon.png"
cat > "$D/tenon.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=Tenon
Comment=CAD for people and AI agents
Exec=tenon %F
Icon=tenon
Categories=Graphics;Engineering;
MimeType=application/x-tenon;
DESK
tar -C dist -czf "dist/$N.tar.gz" "$N"; rm -rf "$D"
du -sh "dist/$N.tar.gz"
