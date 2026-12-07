#!/bin/bash
# Downloads FreeCAD's own sample documents for crates/core/tests/freecad_corpus.rs (decisions/0009).
# They are LGPL-2.1-or-later and stay outside of the repository, in the build cache:
#   macOS  ~/Library/Caches/tenon-build/freecad-corpus
#   Linux  ${XDG_CACHE_HOME:-~/.cache}/tenon-build/freecad-corpus
# TENON_BUILD_CACHE moves the whole cache, TENON_FREECAD_CORPUS this folder alone.
# Safe to run again: a file whose git hash already matches is not downloaded twice.
set -euo pipefail
# the FreeCAD commit the expectations in the test were taken from; change both together
COMMIT=705c418c174b1987210c89cbc2c69c844baa02ec
if [ "$(uname)" = Darwin ]; then CACHE="$HOME/Library/Caches"; else CACHE="${XDG_CACHE_HOME:-$HOME/.cache}"; fi
DEST="${TENON_FREECAD_CORPUS:-${TENON_BUILD_CACHE:-$CACHE/tenon-build}/freecad-corpus}"
URL="https://raw.githubusercontent.com/FreeCAD/FreeCAD/$COMMIT"

# git blob hash and path in the FreeCAD repository (git ls-tree -r $COMMIT)
FILES="
baae50e63e08adc927498353a14e012efa3e9b41 data/examples/EngineBlock.FCStd
e705fdc7cc0d6184abac7d919343769b7b260766 data/examples/PartDesignExample.FCStd
9562ca8c8cb9a32feef0d3e3b54e8ca698fb9514 data/tests/Crank.fcstd
62865209534d98b97652e94d0f288d5141679fb2 data/tests/PadTest.fcstd
6f8fd286908e5e4e8527744f4a892ca4f15c0f9c data/tests/PocketTest.fcstd
ce3ffdb5c9a1cd4100c8dc9154e62b0436c951f4 src/Mod/CAM/CAMTests/Drilling_1.FCStd
087665c9faa73db275db6a8bea43ef8110a9e965 src/Mod/CAM/CAMTests/Fixtures/OpHelix_v0-21.FCStd
7904d947d21b802f32cb9f17b8f6f28d6887394b src/Mod/CAM/CAMTests/Fixtures/test_17748_cam_profile.FCStd
ac1120e4751288ce985e7baed504781c0876ac0d src/Mod/CAM/CAMTests/Fixtures/test_28534_truncated_pocket.FCStd
6f5095b0819b3cdf571d8c781224ad3c8b55bdf5 src/Mod/CAM/CAMTests/Tools/Shape/test-path-tool-bit-shape-00.fcstd
e0b39cbc5a470016d5880f81b87c1e3e6c3217e9 src/Mod/CAM/CAMTests/boxtest.fcstd
f41fc81bc783970a6ebf24e7a06d00c49972ce1a src/Mod/CAM/CAMTests/dressuptest.FCStd
f12d004b0bf7535fb04cc219a83afd76024b3498 src/Mod/CAM/CAMTests/test_adaptive.fcstd
11a15b6a78352cf3bcaf8e4ed832ef26d709815d src/Mod/CAM/CAMTests/test_geomop.fcstd
240d5e7b2763bd65e2cbf2ac1db76ab79a46d400 src/Mod/CAM/CAMTests/test_holes00.fcstd
77b0fd72a09c7eecbe6615ed1ff2e4455cb504a8 src/Mod/CAM/CAMTests/test_profile.fcstd
d6fdf74c45558fc96049edb717118b84bd442e4b src/Mod/CAM/DemoParts/hole_puzzle.fcstd
de1d668249e38afeb5eed4ad581293bd87be1385 src/Mod/CAM/DemoParts/motor_mount_inch.fcstd
5345505ebd0497dcad9bcc85439205dff397ef66 src/Mod/CAM/DemoParts/strange_part_with_holes.fcstd
8f30f27e039798894aa4121a49fc7f3120f49d18 src/Mod/CAM/Tools/Shape/ballend.fcstd
4a3bf00e9231a9311881e654bbf6128add6337d9 src/Mod/CAM/Tools/Shape/bullnose.fcstd
1510b43a79b4223a1797b48be2df5632979f03c5 src/Mod/CAM/Tools/Shape/chamfer.fcstd
9549feab533e664872cbc64990707710723c2359 src/Mod/CAM/Tools/Shape/dovetail.fcstd
0fb12a274ee6d5e25a3a990b692d2da993ab6574 src/Mod/CAM/Tools/Shape/drill.fcstd
dd7c7743a82a1be73aeb76a29ae2d45003f14c9c src/Mod/CAM/Tools/Shape/endmill.fcstd
26bb024c0763eaebb776de08eeab83f13e218135 src/Mod/CAM/Tools/Shape/keyway.fcstd
436f3959d4a36cfa652fb83d17ec995380fa8bd2 src/Mod/CAM/Tools/Shape/lollipop.fcstd
2b6956bb6b6e4ba21f54dbfb6d8d205b5b163bc3 src/Mod/CAM/Tools/Shape/probe.fcstd
671e4a80a494c32a46fbe563bc196cfc9d6377e6 src/Mod/CAM/Tools/Shape/radius.fcstd
dbe615e73daf2f523e10941b54b90d5dd43d8518 src/Mod/CAM/Tools/Shape/reamer.fcstd
bedb7e656c42f1aa40b9428f5e173a05dec25499 src/Mod/CAM/Tools/Shape/slittingsaw.fcstd
f98347fd840476c15914a1fe4a74d11e0cb46291 src/Mod/CAM/Tools/Shape/tap.fcstd
aa578ebd40b8af04d843e5cd2780f2c5f280f7d6 src/Mod/CAM/Tools/Shape/taperedballnose.fcstd
28c90ff47c8b408b5d2486498c06e5fcf44cdbd6 src/Mod/CAM/Tools/Shape/thread-mill.fcstd
412201e1af6c5bfe2ac31cf068e30ec4e2099146 src/Mod/CAM/Tools/Shape/v-bit.fcstd
5facee9ea03621489713e3dca46904b00314caa6 src/Mod/CAM/Tools/ToolHolder/ToolHolderTemplate.FCStd
05ac4ae832e7afad3780f3d0c43bc07c5053e614 src/Mod/Part/parttests/TestTangentMode3-0.21.FCStd
258c53b1bba5d0bafcb2dbcf72fb68afae0c2ead src/Mod/Sketcher/SketcherTests/TestSketchCarbonCopyReverseMapping.FCStd
2a062d836111e2f73384de630e22483b1d0442c8 tests/src/Mod/PartDesign/App/TestModels/ModelFromV021.FCStd
400bac8fb7adc74659abb377cdf94fe2899ab0de tests/src/Mod/PartDesign/App/TestModels/TwoLengthsPadCrossObjectRef.FCStd
9dce1046354df2fa3dfab314558dd2d4f27663af tests/src/Mod/PartDesign/App/TestModels/TwoLengthsPadCyclicExpr.FCStd
8821a1faa304a661db45e5e98609e52ff0cf3653 tests/src/Mod/PartDesign/App/TestModels/TwoLengthsPadWithExpression.FCStd
"

blob() { # the hash git gives a file, without git
  printf 'blob %s\0' "$(wc -c <"$1" | tr -d ' ')" | cat - "$1" | shasum -a 1 | cut -d' ' -f1
}

mkdir -p "$DEST"
got=0 kept=0
while read -r hash path; do
  [ -n "$path" ] || continue
  out="$DEST/$path"
  if [ -f "$out" ] && [ "$(blob "$out")" = "$hash" ]; then
    kept=$((kept + 1))
    continue
  fi
  mkdir -p "$(dirname "$out")"
  curl -fsSL --retry 3 -o "$out.part" "$URL/$path"
  if [ "$(blob "$out.part")" != "$hash" ]; then
    rm -f "$out.part"
    echo "fetch-freecad-corpus: $path does not match its hash $hash at $COMMIT" >&2
    exit 1
  fi
  mv "$out.part" "$out"
  got=$((got + 1))
done <<<"$FILES"

cat >"$DEST/SOURCE.md" <<EOF
# FreeCAD sample documents

Downloaded by \`scripts/fetch-freecad-corpus.sh\` of Tenon for its import tests. Not part of Tenon.

- Source: https://github.com/FreeCAD/FreeCAD
- Commit: $COMMIT
- License: LGPL-2.1-or-later (FreeCAD and its data files), see https://github.com/FreeCAD/FreeCAD/blob/$COMMIT/LICENSE
- Downloaded: $(date -u +%Y-%m-%d)

Files keep their paths in the FreeCAD repository.
EOF
echo "$COMMIT" >"$DEST/COMMIT"
echo "FreeCAD corpus in $DEST: $got downloaded, $kept already there"
