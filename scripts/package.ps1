# Builds the Windows release of noxx into dist/:
#   noxx_<version>_x64-setup.exe       NSIS installer (scripts/windows/installer.nsi)
#   noxx_<version>_x64-setup.exe.sig  updater signature, when TAURI_SIGNING_PRIVATE_KEY is set
#   noxx_<version>_x64-portable.zip   noxx\noxx.exe plus the `portable` marker
# Usage (from the repo root): powershell -ExecutionPolicy Bypass -File scripts/package.ps1 [-NoBuild]
#   -NoBuild  package the existing target\release\noxx.exe instead of building it
param([switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
  $meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
  if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed ($LASTEXITCODE)" }
  $version = ($meta.packages | Where-Object { $_.name -eq 'noxx' }).version
  $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { $meta.target_directory }
  $exe = Join-Path $target 'release/noxx.exe'

  if (-not $NoBuild) {
    cargo build --release --locked --bin noxx
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
  }
  if (-not (Test-Path $exe)) { throw "$exe not found" }

  $dist = Join-Path $root 'dist'
  New-Item -ItemType Directory -Force $dist | Out-Null

  # Installer. makensis from PATH, the default NSIS folder, or the copy the Tauri CLI caches.
  $makensis = (Get-Command makensis -ErrorAction SilentlyContinue).Source
  if (-not $makensis) {
    $makensis = @(
      "${env:ProgramFiles(x86)}\NSIS\makensis.exe",
      "$env:ProgramFiles\NSIS\makensis.exe",
      "$env:LOCALAPPDATA\tauri\NSIS\makensis.exe"
    ) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
  }
  if (-not $makensis) { throw 'makensis not found (install NSIS 3)' }

  $setup = Join-Path $dist "noxx_${version}_x64-setup.exe"
  $core = ($version -split '[-+]')[0]
  & $makensis /V2 /INPUTCHARSET UTF8 `
    "/DVERSION=$version" "/DVIVERSION=$core.0" `
    "/DSRCEXE=$((Resolve-Path $exe).Path)" `
    "/DICON=$(Join-Path $root 'assets\brand\noxx.ico')" `
    "/DOUTFILE=$setup" `
    (Join-Path $root 'scripts\windows\installer.nsi')
  if ($LASTEXITCODE -ne 0) { throw "makensis failed ($LASTEXITCODE)" }

  # Updater signature (minisign, the format tauri-plugin-updater and noxx-core's updater check).
  if ($env:TAURI_SIGNING_PRIVATE_KEY) {
    npx --yes @tauri-apps/cli@^2 signer sign --app-version $version $setup
    if ($LASTEXITCODE -ne 0) { throw "signing failed ($LASTEXITCODE)" }
    if (-not (Test-Path "$setup.sig")) { throw "no signature written for $setup" }
  }

  # Portable: the exe plus a `portable` marker, so data stays in .\data next to it
  $stage = Join-Path $dist 'portable'
  if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
  New-Item -ItemType Directory -Force (Join-Path $stage 'noxx') | Out-Null
  Copy-Item $exe (Join-Path $stage 'noxx/noxx.exe')
  Set-Content -Encoding ascii (Join-Path $stage 'noxx/portable') 'This file makes noxx portable: settings, library and login are kept in the data folder next to noxx.exe. Delete it to use %APPDATA% instead.'
  $zip = Join-Path $dist "noxx_${version}_x64-portable.zip"
  if (Test-Path $zip) { Remove-Item -Force $zip }
  Compress-Archive -Path (Join-Path $stage 'noxx') -DestinationPath $zip
  Remove-Item -Recurse -Force $stage

  Get-ChildItem $dist | Format-Table Name, Length
} finally { Pop-Location }
