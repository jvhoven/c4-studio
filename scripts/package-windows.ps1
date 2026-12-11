# Builds C4 Studio and the `c4` command line tool for Windows (x64) and packs
# them into dist\C4-Studio-<version>-windows-x64.zip.
#
# Run on Windows with Rust and the Windows SDK (for fxc.exe, which GPUI uses
# to compile its shaders). Used by .github/workflows/build.yml.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$version = $env:VERSION
if (-not $version) {
    $version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(.*)"' | Select-Object -First 1).Matches[0].Groups[1].Value
}
$target = "x86_64-pc-windows-msvc"

cargo build --release --locked --target $target -p c4studio -p c4-cli
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$dist = "dist"
$name = "C4-Studio-$version-windows-x64"
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path $stage, (Join-Path $stage "skills") | Out-Null

Copy-Item "target\$target\release\c4studio.exe" $stage
Copy-Item "target\$target\release\c4.exe" $stage
Copy-Item README.md, LICENSE $stage
Copy-Item assets\fonts\LICENSE-Inter.txt $stage
Copy-Item .claude\skills\c4-model (Join-Path $stage "skills") -Recurse

$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip
Remove-Item $stage -Recurse -Force

Write-Host "Built $zip"
Get-ChildItem $dist
