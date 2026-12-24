# Sets the environment for cross-compiling RustCord to Android (arm64-v8a)
# with the Android SDK/NDK installed on this PC. Dot-source it:
#   . .\scripts\android-env.ps1
$ErrorActionPreference = 'Continue'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$sdk = Join-Path $env:LOCALAPPDATA 'Android\Sdk'
if (-not (Test-Path $sdk)) { throw "No encuentro el SDK de Android en $sdk" }

$ndkVer = (Get-ChildItem (Join-Path $sdk 'ndk') | Sort-Object Name -Descending | Select-Object -First 1).Name
$btVer = (Get-ChildItem (Join-Path $sdk 'build-tools') | Sort-Object Name -Descending | Select-Object -First 1).Name
$platform = (Get-ChildItem (Join-Path $sdk 'platforms') | Sort-Object Name -Descending | Select-Object -First 1).FullName
$ndkBin = Join-Path $sdk "ndk\$ndkVer\toolchains\llvm\prebuilt\windows-x86_64\bin"
$btDir = Join-Path $sdk "build-tools\$btVer"

$triple = 'aarch64-linux-android'
$clangTarget = "$triple`26"
$suffix = $triple -replace '-', '_'

$env:Path = "$ndkBin;$env:Path"
$env:ANDROID_HOME = $sdk
$env:ANDROID_SDK_ROOT = $sdk
$env:ANDROID_NDK_HOME = Join-Path $sdk "ndk\$ndkVer"
$env:ANDROID_NDK_ROOT = $env:ANDROID_NDK_HOME
Set-Item -Path "Env:CC_$suffix" -Value 'clang.exe'
Set-Item -Path "Env:CXX_$suffix" -Value 'clang++.exe'
Set-Item -Path "Env:AR_$suffix" -Value 'llvm-ar.exe'
Set-Item -Path "Env:CARGO_TARGET_$($suffix.ToUpper())_LINKER" -Value 'clang.exe'
Set-Item -Path "Env:BINDGEN_EXTRA_CLANG_ARGS_$suffix" -Value "--target=$clangTarget"
Set-Item -Path "Env:CFLAGS_$suffix" -Value "--target=$clangTarget"
Set-Item -Path "Env:CXXFLAGS_$suffix" -Value "--target=$clangTarget"
$env:CMAKE_GENERATOR = 'Ninja'
$env:ANDROID_ABI = 'arm64-v8a'
$ninja = Get-Command ninja -ErrorAction SilentlyContinue
if ($ninja) { $env:CMAKE_MAKE_PROGRAM = $ninja.Source }
$env:LIBCLANG_PATH = $ndkBin
$env:RUSTFLAGS = "-C link-arg=--target=$clangTarget"

$env:RC_REPO = $repo
$env:RC_SDK = $sdk
$env:RC_NDK = $env:ANDROID_NDK_HOME
$env:RC_NDK_BIN = $ndkBin
$env:RC_BT = $btDir
$env:RC_PLATFORM = $platform
$env:RC_TRIPLE = $triple
$env:RC_NDK_VER = $ndkVer
