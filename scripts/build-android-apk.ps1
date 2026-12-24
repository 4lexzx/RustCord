<#
.SYNOPSIS
  Builds RustCord for Android (arm64-v8a) and packages a signed APK.

.DESCRIPTION
  Steps: cargo build --release for aarch64-linux-android (librustcord.so) ->
  aapt2 (manifest + res) -> javac + d8 (apps/rustcord/android/java) ->
  python zipfile adds lib/arm64-v8a/librustcord.so, classes.dex and
  libc++_shared.so -> zipalign -P 16 4 -> apksigner (debug keystore).

  Output: target/android-apk/RustCord-Android.apk

  .\scripts\build-android-apk.ps1
  .\scripts\build-android-apk.ps1 -SkipCargo
  .\scripts\build-android-apk.ps1 -SkipCargo -Install -Demo
#>
param(
    [switch]$SkipCargo,
    [switch]$Install,
    [switch]$Demo
)
$ErrorActionPreference = 'Continue'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
. (Join-Path $PSScriptRoot 'android-env.ps1')

$stage = Join-Path $repo 'target\android-apk'
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $stage | Out-Null

$out = Join-Path $stage 'RustCord-Android.apk'

if (-not $SkipCargo) {
    Push-Location $repo
    & cargo build -p rustcord --lib --release --target $env:RC_TRIPLE
    $code = $LASTEXITCODE
    Pop-Location
    if ($code -ne 0) { throw "cargo build failed ($code)" }
}

$so = Join-Path $repo "target\$env:RC_TRIPLE\release\librustcord.so"
if (-not (Test-Path $so)) { throw "Missing $so" }

$androidDir = Join-Path $repo 'apps\rustcord\android'
$res = Join-Path $androidDir 'res'
$manifest = Join-Path $androidDir 'AndroidManifest.xml'
$aapt2 = Join-Path $env:RC_BT 'aapt2.exe'
$androidJar = Join-Path $env:RC_PLATFORM 'android.jar'

# 1. Resources and manifest.
$resZip = Join-Path $stage 'res.zip'
& $aapt2 compile --dir $res -o $resZip
if ($LASTEXITCODE -ne 0) { throw 'aapt2 compile failed' }
$unsigned = Join-Path $stage 'unsigned.apk'
& $aapt2 link -o $unsigned -I $androidJar --manifest $manifest --auto-add-overlay $resZip
if ($LASTEXITCODE -ne 0) { throw 'aapt2 link failed' }

# 2. Java -> classes.dex.
$clsDir = Join-Path $stage 'classes'
New-Item -ItemType Directory -Force $clsDir | Out-Null
$javaSrc = Get-ChildItem (Join-Path $androidDir 'java') -Recurse -Filter *.java | ForEach-Object { $_.FullName }
& javac -encoding UTF-8 -cp $androidJar -d $clsDir @javaSrc
if ($LASTEXITCODE -ne 0) { throw 'javac failed' }
$classFiles = Get-ChildItem -Recurse $clsDir -Filter *.class | ForEach-Object { $_.FullName }
& (Join-Path $env:RC_BT 'd8.bat') --min-api 26 --output $stage @classFiles
if ($LASTEXITCODE -ne 0) { throw 'd8 failed' }
$dexPath = Join-Path $stage 'classes.dex'
if (-not (Test-Path $dexPath)) { throw 'd8 produced no classes.dex' }

# 3. Native library + dex + libc++_shared.so into the APK (zipfile, forward slashes).
$stlPath = Join-Path $env:RC_NDK "toolchains\llvm\prebuilt\windows-x86_64\sysroot\usr\lib\$env:RC_TRIPLE\libc++_shared.so"
if (-not (Test-Path $stlPath)) { throw "Missing STL $stlPath" }
$abi = 'arm64-v8a'
$env:PYTHONIOENCODING = 'utf-8'
python -c "import zipfile,sys; z=zipfile.ZipFile(sys.argv[1],'a',zipfile.ZIP_DEFLATED); z.write(sys.argv[2],'lib/'+sys.argv[4]+'/librustcord.so'); z.write(sys.argv[3],'classes.dex'); z.write(sys.argv[5],'lib/'+sys.argv[4]+'/libc++_shared.so'); z.close()" $unsigned $so $dexPath $abi $stlPath
if ($LASTEXITCODE -ne 0) { throw 'zipfile failed' }

# 4. Align (16 KB pages + 4 byte) and sign with the debug key.
$aligned = Join-Path $stage 'aligned.apk'
& (Join-Path $env:RC_BT 'zipalign.exe') -f -P 16 4 $unsigned $aligned
if ($LASTEXITCODE -ne 0) { throw 'zipalign failed' }

$ks = Join-Path $env:USERPROFILE '.android\debug.keystore'
if (-not (Test-Path $ks)) { throw "Missing debug keystore $ks" }
& (Join-Path $env:RC_BT 'apksigner.bat') sign --ks $ks --ks-pass pass:android --key-pass pass:android `
    --v1-signing-enabled true --v2-signing-enabled true --out $out $aligned
if ($LASTEXITCODE -ne 0) { throw 'apksigner sign failed' }
& (Join-Path $env:RC_BT 'apksigner.bat') verify $out
if ($LASTEXITCODE -ne 0) { throw 'apksigner verify failed' }

$size = [math]::Round((Get-Item $out).Length / 1MB, 2)
Write-Host "APK ready: $out  ($size MB)"

if ($Install) {
    $adb = Join-Path $env:RC_SDK 'platform-tools\adb.exe'
    & $adb install -r $out
    if ($LASTEXITCODE -ne 0) { throw 'adb install failed' }
    if ($Demo) {
        & $adb shell am start -W -n 'app.rustcord.android/.MainActivity' --ez demo true
    } else {
        & $adb shell am start -W -n 'app.rustcord.android/.MainActivity'
    }
}
