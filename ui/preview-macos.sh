#!/bin/sh
set -eu
cd "$(dirname "$0")"
bin=${TENON_BIN:-/Applications/Tenon.app/Contents/MacOS/tenon}
if [ ! -x "$bin" ]; then
  echo "Install Tenon or set TENON_BIN to a compatible executable." >&2
  exit 1
fi
if [ ! -d node_modules ]; then
  echo "Run npm ci in the ui directory first." >&2
  exit 1
fi
npm run build
TENON_HOME=$(mktemp -d "${TMPDIR:-/tmp}/tenon-ui-preview.XXXXXX")
TENON_UI_DIR="$PWD/dist"
export TENON_HOME TENON_UI_DIR
echo "Preview uses separate data. Open the interface address printed below."
exec "$bin" serve --port "${1:-7950}"
