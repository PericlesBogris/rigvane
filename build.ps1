# Builds Rigvane.exe with Rigvane Sensor embedded.
# Output: dist\Rigvane.exe (and builds\Rigvane-v<version>.exe outside CI).
# -Arm64 also builds dist\Rigvane-arm64.exe for Windows on ARM. It has no sensor:
# the sensor reads x86 CPUs. Needs `rustup target add aarch64-pc-windows-msvc`
# and the MSVC ARM64 build tools.
param([switch]$Arm64)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo build --release --locked -p rigvane-sensor
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$env:RIGVANE_SENSOR_BIN = (Resolve-Path 'target\release\RigvaneSensor.exe').Path
cargo build --release --locked -p rigvane
$code = $LASTEXITCODE
Remove-Item Env:\RIGVANE_SENSOR_BIN
if ($code -ne 0) { exit $code }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item 'target\release\Rigvane.exe' 'dist\Rigvane.exe' -Force

if (-not $env:CI) {
    $version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    New-Item -ItemType Directory -Force builds | Out-Null
    Copy-Item 'dist\Rigvane.exe' "builds\Rigvane-v$version.exe" -Force
    Write-Host "builds\Rigvane-v$version.exe"
}
Write-Host 'dist\Rigvane.exe'

if ($Arm64) {
    cargo build --release --locked -p rigvane --target aarch64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Copy-Item 'target\aarch64-pc-windows-msvc\release\Rigvane.exe' 'dist\Rigvane-arm64.exe' -Force
    Write-Host 'dist\Rigvane-arm64.exe'
}
