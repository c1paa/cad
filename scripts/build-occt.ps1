# Builds the OpenCASCADE toolkits Tenon needs as static libraries with Visual C++ (Windows).
# The same as build-occt.sh; the result goes to $env:TENON_OCCT_DIR, default %USERPROFILE%\.cache\tenon-build\occt
$ErrorActionPreference = "Stop"
$version = if ($env:OCCT_TAG) { $env:OCCT_TAG } else { "V8_0_2" }
$root = if ($env:TENON_BUILD_CACHE) { $env:TENON_BUILD_CACHE } else { Join-Path $env:USERPROFILE ".cache\tenon-build" }
$prefix = if ($env:TENON_OCCT_DIR) { $env:TENON_OCCT_DIR } else { Join-Path $root "occt" }
if (Test-Path (Join-Path $prefix "lib\TKernel.lib")) { Write-Host "OpenCASCADE is already built in $prefix"; exit 0 }
New-Item -ItemType Directory -Force -Path "$root\build" | Out-Null
if (-not (Test-Path "$root\occt-src")) { git clone --depth 1 -b $version https://github.com/Open-Cascade-SAS/OCCT.git "$root\occt-src" }
$off = @("FoundationClasses", "ModelingData", "ModelingAlgorithms", "ApplicationFramework", "DataExchange", "Visualization", "Draw") | ForEach-Object { "-DBUILD_MODULE_$_=OFF" }
cmake -S "$root\occt-src" -B "$root\build" -G "Visual Studio 17 2022" -A x64 `
  -DBUILD_LIBRARY_TYPE=Static -DCMAKE_INSTALL_PREFIX="$prefix" -DINSTALL_DIR_LAYOUT=Unix `
  -DINSTALL_DIR_LIB=lib -DINSTALL_DIR_INCLUDE=include/opencascade -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL @off `
  "-DBUILD_ADDITIONAL_TOOLKITS=TKDESTEP TKDEIGES TKFillet TKOffset TKFeat TKBool TKPrim TKHLR TKHelix TKMesh TKShHealing TKXCAF" `
  -DUSE_FREETYPE=OFF -DUSE_OPENGL=OFF -DUSE_D3D=OFF -DUSE_TK=OFF -DUSE_VTK=OFF -DUSE_TBB=OFF -DUSE_RAPIDJSON=OFF `
  -DUSE_FREEIMAGE=OFF -DUSE_DRACO=OFF -DBUILD_DOC_Overview=OFF -DBUILD_USE_PCH=OFF -DBUILD_GTEST=OFF
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cmake --build "$root\build" --config Release --target INSTALL -- /m
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Remove-Item -Recurse -Force "$root\build"
Write-Host "OpenCASCADE is ready in $prefix"
