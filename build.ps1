# Builds VitalPane.exe with VitalPane Sensor embedded.
# Output: dist\VitalPane.exe (and builds\VitalPane-v<version>.exe outside CI).
# -Arm64 also builds dist\VitalPane-arm64.exe for Windows on ARM. It has no sensor:
# the sensor reads x86 CPUs. Needs `rustup target add aarch64-pc-windows-msvc`
# and the MSVC ARM64 build tools.
param([switch]$Arm64)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo build --release --locked -p vitalpane-sensor
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$env:VITALPANE_SENSOR_BIN = (Resolve-Path 'target\release\VitalPaneSensor.exe').Path
cargo build --release --locked -p vitalpane
$code = $LASTEXITCODE
Remove-Item Env:\VITALPANE_SENSOR_BIN
if ($code -ne 0) { exit $code }

New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item 'target\release\VitalPane.exe' 'dist\VitalPane.exe' -Force

if (-not $env:CI) {
    $version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    New-Item -ItemType Directory -Force builds | Out-Null
    Copy-Item 'dist\VitalPane.exe' "builds\VitalPane-v$version.exe" -Force
    Write-Host "builds\VitalPane-v$version.exe"
}
Write-Host 'dist\VitalPane.exe'

if ($Arm64) {
    cargo build --release --locked -p vitalpane --target aarch64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Copy-Item 'target\aarch64-pc-windows-msvc\release\VitalPane.exe' 'dist\VitalPane-arm64.exe' -Force
    Write-Host 'dist\VitalPane-arm64.exe'
}
