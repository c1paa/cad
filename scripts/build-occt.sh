#!/bin/bash
# Builds the few OpenCASCADE toolkits Tenon needs as static libraries.
# Takes 30-60 minutes once; the result lives outside of the repository and is reused.
set -euo pipefail
VERSION="${OCCT_TAG:-V8_0_2}"
if [ "$(uname)" = Darwin ]; then CACHE="$HOME/Library/Caches"; else CACHE="${XDG_CACHE_HOME:-$HOME/.cache}"; fi
ROOT="${TENON_BUILD_CACHE:-$CACHE/tenon-build}"
PREFIX="${TENON_OCCT_DIR:-$ROOT/occt}"
[ -f "$PREFIX/lib/libTKernel.a" ] && { echo "OpenCASCADE is already built in $PREFIX"; exit 0; }
mkdir -p "$ROOT/build"
[ -d "$ROOT/occt-src" ] || git clone --depth 1 -b "$VERSION" https://github.com/Open-Cascade-SAS/OCCT.git "$ROOT/occt-src"
OFF=""
for m in FoundationClasses ModelingData ModelingAlgorithms ApplicationFramework DataExchange Visualization Draw; do OFF="$OFF -DBUILD_MODULE_$m=OFF"; done
cmake -S "$ROOT/occt-src" -B "$ROOT/build" -G "Unix Makefiles" \
  -DCMAKE_BUILD_TYPE=Release -DBUILD_LIBRARY_TYPE=Static -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0 \
  -DCMAKE_INSTALL_PREFIX="$PREFIX" -DCMAKE_CXX_FLAGS="-ffunction-sections -fdata-sections -w" $OFF \
  -DBUILD_ADDITIONAL_TOOLKITS="TKDESTEP TKDEIGES TKFillet TKOffset TKFeat TKBool TKPrim TKHLR TKHelix TKMesh TKShHealing TKXCAF" \
  -DUSE_FREETYPE=OFF -DUSE_OPENGL=OFF -DUSE_TK=OFF -DUSE_VTK=OFF -DUSE_TBB=OFF -DUSE_RAPIDJSON=OFF \
  -DUSE_FREEIMAGE=OFF -DUSE_DRACO=OFF -DBUILD_DOC_Overview=OFF -DBUILD_USE_PCH=OFF -DBUILD_GTEST=OFF
make -C "$ROOT/build" -j"${OCCT_JOBS:-$(sysctl -n hw.ncpu 2>/dev/null || nproc)}" install
rm -rf "$ROOT/build"   # several gigabytes of object files
echo "OpenCASCADE is ready in $PREFIX"
