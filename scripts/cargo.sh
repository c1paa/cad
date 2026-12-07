#!/bin/sh
# cargo for every Mac, managed ones too: scripts/cargo.sh test --workspace, scripts/cargo.sh build -p tenon, ...
# With OBJC2_PATCHED=1 (school or company Macs whose management software kills processes with a forbidden word in their
# command line, see scripts/objc2-patched.toml) cargo takes the objc2 crates whose feature names lack that word. The patch
# rewrites three entries of Cargo.lock; they are put back afterwards so that git sees only changes made on purpose.
set -e
cd "$(dirname "$0")/.."
[ -n "${OBJC2_PATCHED:-}" ] || exec cargo "$@"
# first let cargo record dependencies added on purpose (no compiler runs here), then keep that lock file
cargo metadata --format-version 1 >/dev/null
keep=$(mktemp)
cp Cargo.lock "$keep"
trap 'cp "$keep" Cargo.lock; rm -f "$keep"' EXIT INT TERM
cargo --config scripts/objc2-patched.toml "$@"
