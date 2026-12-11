# Builds the Android app of noxx (arm64) into dist/noxx_<version>_arm64-debug.apk:
#   1. crates/noxx-android -> android/app/src/main/jniLibs/arm64-v8a/libnoxx_android.so (cargo-ndk)
#   2. the Gradle project in android/ -> a debug-signed APK
# Usage (from the repo root): powershell -ExecutionPolicy Bypass -File scripts/package-android.ps1 [-NoBuild]
#   -NoBuild  package the .so already in jniLibs instead of building it
# Needs: rustup target aarch64-linux-android, cargo-ndk, the NDK, the SDK (platform 35) and a JDK.
# ANDROID_HOME / ANDROID_NDK_HOME / JAVA_HOME / GRADLE_USER_HOME override the defaults below.
param([switch]$NoBuild)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Set-Default([string]$name, [string]$value) {
  if (-not [Environment]::GetEnvironmentVariable($name)) { [Environment]::SetEnvironmentVariable($name, $value) }
}
Set-Default 'ANDROID_HOME' 'E:\Android\sdk'
Set-Default 'ANDROID_NDK_HOME' 'E:\Android\android-ndk-r30'
Set-Default 'GRADLE_USER_HOME' 'E:\Android\gradle-home'
Set-Default 'JAVA_HOME' (Get-ChildItem "$env:LOCALAPPDATA\Programs\Java" -Directory -ErrorAction SilentlyContinue |
  Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty FullName)
foreach ($v in 'ANDROID_HOME', 'ANDROID_NDK_HOME', 'JAVA_HOME') {
  $p = [Environment]::GetEnvironmentVariable($v)
  if (-not $p -or -not (Test-Path $p)) { throw "$v not found ($p)" }
}

Push-Location $root
try {
  $meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
  if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed ($LASTEXITCODE)" }
  $version = ($meta.packages | Where-Object { $_.name -eq 'noxx' }).version
  $jni = Join-Path $root 'android\app\src\main\jniLibs'

  if (-not $NoBuild) {
    cargo ndk -t arm64-v8a -P 26 -o $jni build -p noxx-android --release
    if ($LASTEXITCODE -ne 0) { throw "cargo ndk build failed ($LASTEXITCODE)" }
  }
  # gpui-mobile also builds as its own cdylib; it is linked into libnoxx_android.so already.
  Remove-Item (Join-Path $jni 'arm64-v8a\libgpui_mobile.so') -ErrorAction SilentlyContinue
  if (-not (Test-Path (Join-Path $jni 'arm64-v8a\libnoxx_android.so'))) { throw "libnoxx_android.so not in $jni" }

  Push-Location (Join-Path $root 'android')
  try {
    "sdk.dir=$($env:ANDROID_HOME -replace '\\', '/')" | Set-Content -Encoding ascii local.properties
    & .\gradlew.bat --no-daemon assembleDebug
    if ($LASTEXITCODE -ne 0) { throw "gradle failed ($LASTEXITCODE)" }
  } finally { Pop-Location }

  $dist = Join-Path $root 'dist'
  New-Item -ItemType Directory -Force $dist | Out-Null
  $apk = Join-Path $dist "noxx_${version}_arm64-debug.apk"
  Copy-Item (Join-Path $root 'android\app\build\outputs\apk\debug\app-debug.apk') $apk -Force
  Write-Host "built $apk"
} finally { Pop-Location }
