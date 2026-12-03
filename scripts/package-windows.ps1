# Builds dist\tenon-VERSION-windows-x64.zip. Needs Visual Studio 2022 with C++, cmake, cargo and node.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")
& "$PSScriptRoot\build-occt.ps1"; if ($LASTEXITCODE) { exit $LASTEXITCODE }
Push-Location ui; npm ci --silent --no-audit --no-fund; npm run --silent build; Pop-Location
cargo build --release -p tenon; if ($LASTEXITCODE) { exit $LASTEXITCODE }
$v = (Select-String -Path Cargo.toml -Pattern '^version = "(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$n = "tenon-$v-windows-x64"; $d = "dist\$n"
Remove-Item -Recurse -Force $d -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $d | Out-Null
Copy-Item target\release\tenon.exe, LICENSE $d
Copy-Item -Recurse addons "$d\addons"
Compress-Archive -Force -Path $d -DestinationPath "dist\$n.zip"
Remove-Item -Recurse -Force $d
Get-Item "dist\$n.zip"
