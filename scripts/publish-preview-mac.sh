#!/bin/bash
# Publish only a locally built signed Tenon app; Preview picks it up on its next launch.
set -euo pipefail

usage() {
  cat <<'HELP'
Usage: publish-preview-mac.sh --app /absolute/path/Tenon.app --revision FULL_GIT_SHA [--install-launcher]
Optional: --expect-sha256 HASH verifies the signed input binary before publishing.
Use --install-launcher for the first publish only. A running Preview is never closed.
Set both TENON_PREVIEW_ROOT and TENON_PREVIEW_APPLICATIONS to absolute disposable directories for tests.
HELP
}
src= rev= expected= install=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --app|--revision|--expect-sha256)
      [ "$#" -ge 2 ] || { usage >&2; exit 64; }
      case "$1" in --app) src="$2";; --revision) rev="$2";; --expect-sha256) expected="$2";; esac
      shift 2;;
    --install-launcher) install=1; shift;;
    -h|--help) usage; exit 0;;
    *) usage >&2; exit 64;;
  esac
done
die() { printf '%s\n' "$*" >&2; exit 1; }
[[ "$src" == /* && "$rev" =~ ^[0-9a-f]{40}$ ]] || { usage >&2; exit 64; }
case "${TENON_PREVIEW_ROOT:+set}:${TENON_PREVIEW_APPLICATIONS:+set}" in :|set:set) ;; *) die "Set both preview test directories, not just one.";; esac
root="${TENON_PREVIEW_ROOT:-$HOME/Library/Application Support/Tenon Preview}"
apps="${TENON_PREVIEW_APPLICATIONS:-$HOME/Applications}"
[[ "$root" == /* && "$apps" == /* ]] || die "Preview directories must be absolute."
[[ ! -L "$root" && ! -L "$apps" ]] || die "Refusing symlinked preview destination directories."
safe_dir() {
  case "$1" in /Applications|/Applications/*|"$HOME/Library/Application Support/Tenon"|"$HOME/Library/Application Support/Tenon/"*|/) return 1;; esac
}
safe_dir "$root" && safe_dir "$apps" || die "Refusing a system or regular Tenon destination."
exe=Contents/MacOS/tenon
plist=Contents/Info.plist
pb=/usr/libexec/PlistBuddy
sha() { /usr/bin/shasum -a 256 "$1" | /usr/bin/awk '{print $1}'; }
verify() { /usr/bin/codesign --verify --deep --strict "$1"; }
[ -f "$src/$exe" ] && [ -f "$src/$plist" ] || die "The source is not a packaged Tenon app."
[ "$("$pb" -c 'Print CFBundleIdentifier' "$src/$plist")" = org.tenon.cad ] || die "Expected the regular Tenon release bundle as input."
verify "$src" || die "Source app signature verification failed."
input_hash=$(sha "$src/$exe")
[ -z "$expected" ] || [ "$input_hash" = "$expected" ] || die "Input binary does not match the expected SHA-256."
mkdir -p "$root" "$apps"
root=$(cd "$root" && pwd -P)
apps=$(cd "$apps" && pwd -P)
safe_dir "$root" && safe_dir "$apps" || die "Refusing a system or regular Tenon destination."
for child in releases data; do [ ! -L "$root/$child" ] || die "Refusing symlinked Preview $child."; done
[ ! -e "$root/current" ] || [ -L "$root/current" ] || die "Preview current is not the expected symlink."
mkdir -p "$root/releases" "$root/data"
lock="$root/.publish.lock"
mkdir "$lock" 2>/dev/null || die "A Preview publish is already in progress (or left a stale .publish.lock)."
temp= launcher_stage=
cleanup() {
  if [ -n "$launcher_stage" ] && [ -d "$launcher_stage" ]; then /bin/rm -rf -- "$launcher_stage"; fi
  if [ -n "$temp" ] && [ -d "$temp" ]; then /bin/rm -rf -- "$temp"; fi
  /bin/rmdir "$lock" 2>/dev/null || true
}
trap cleanup EXIT
temp=$(mktemp -d "$root/.publish.XXXXXX")
id="$rev-${input_hash:0:16}"
release="$root/releases/$id"
app="$release/Tenon Preview.app"
[ ! -L "$release" ] || die "Refusing symlinked release path."
if [ ! -e "$release" ]; then
  bundle="$temp/release/Tenon Preview.app"
  mkdir -p "$temp/release"
  /usr/bin/ditto "$src" "$bundle"
  [ "$(sha "$bundle/$exe")" = "$input_hash" ] || die "Staged executable failed verification."
  q="$bundle/$plist"
  "$pb" -c 'Set :CFBundleIdentifier org.tenon.cad.preview' -c 'Set :CFBundleName Tenon Preview' -c 'Set :CFBundleDisplayName Tenon Preview' "$q"
  "$pb" -c 'Delete :CFBundleDocumentTypes' "$q" 2>/dev/null || true
  "$pb" -c 'Delete :UTExportedTypeDeclarations' "$q" 2>/dev/null || true
  /usr/bin/plutil -insert TenonPreviewRevision -string "$rev" "$q"
  /usr/bin/plutil -insert TenonPreviewInputSHA256 -string "$input_hash" "$q"
  /usr/bin/codesign --force --deep --sign - "$bundle"
  verify "$bundle"
  /bin/mv "$temp/release" "$release"
fi
verify "$app"
[ "$("$pb" -c 'Print TenonPreviewRevision' "$app/$plist")" = "$rev" ] || die "Stored revision mismatch."
[ "$("$pb" -c 'Print TenonPreviewInputSHA256' "$app/$plist")" = "$input_hash" ] || die "Stored input hash mismatch."
launcher="$apps/Tenon Preview.app"
if [ "$install" -eq 1 ] && [ ! -e "$launcher" ] && [ ! -L "$launcher" ]; then
  here=$(cd "$(dirname "$0")" && pwd -P)
  launcher_stage=$(mktemp -d "$apps/.tenon-preview-launcher.XXXXXX")
  staged="$launcher_stage/Tenon Preview.app"
  mkdir -p "$staged/Contents/MacOS" "$staged/Contents/Resources"
  /usr/bin/clang -fobjc-arc -framework AppKit -framework Security -mmacosx-version-min=12.0 "$here/tenon-preview-launcher.m" -o "$staged/Contents/MacOS/TenonPreview"
  q="$staged/$plist"
  /usr/bin/plutil -create xml1 "$q"
  /usr/bin/plutil -insert CFBundleIdentifier -string org.tenon.cad.preview.launcher "$q"
  /usr/bin/plutil -insert CFBundleName -string 'Tenon Preview' "$q"
  /usr/bin/plutil -insert CFBundleDisplayName -string 'Tenon Preview' "$q"
  /usr/bin/plutil -insert CFBundleExecutable -string TenonPreview "$q"
  /usr/bin/plutil -insert CFBundlePackageType -string APPL "$q"
  /usr/bin/plutil -insert CFBundleVersion -string 1 "$q"
  /usr/bin/plutil -insert LSUIElement -bool YES "$q"
  /usr/bin/plutil -insert TenonPreviewRoot -string "$root" "$q"
  if [ -f "$app/Contents/Resources/Tenon.icns" ]; then
    /bin/cp "$app/Contents/Resources/Tenon.icns" "$staged/Contents/Resources/"
    /usr/bin/plutil -insert CFBundleIconFile -string Tenon "$q"
  fi
  /usr/bin/codesign --force --deep --sign - "$staged"
  verify "$staged"
  /bin/mv "$staged" "$launcher"
fi
if [ "$install" -eq 1 ]; then
  [ ! -L "$launcher" ] || die "Refusing to overwrite an unrelated Preview launcher."
  verify "$launcher"
  [ "$("$pb" -c 'Print CFBundleIdentifier' "$launcher/$plist")" = org.tenon.cad.preview.launcher ] || die "Existing launcher has a different identity."
  [ "$("$pb" -c 'Print TenonPreviewRoot' "$launcher/$plist")" = "$root" ] || die "Existing launcher uses a different releases directory."
fi
/bin/ln -s "releases/$id" "$temp/current"
/bin/mv -hf "$temp/current" "$root/current"
printf 'Preview published: %s\nRelease: %s\nPreview data: %s/data\n' "$rev" "$app" "$root"
if [ -d "$launcher" ]; then printf 'Open: %s\n' "$launcher"; fi
printf '%s\n' 'The latest local build opens after Preview has exited. A running instance is never closed.'
