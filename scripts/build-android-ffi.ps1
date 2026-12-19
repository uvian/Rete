# Build lm-ffi shared libraries for Android (arm64-v8a & x86_64) and generate Kotlin UniFFI bindings.
# Compatible with Windows PowerShell 5.1 and PowerShell 7+.
$ErrorActionPreference = "Stop"

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot "..")
Set-Location $RepoRoot

if (Test-Path "D:\") {
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = "D:\Cache\cargo" }
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "D:\Cache\limes\cargo-target" }
    if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = "D:\Android\Sdk" }
    if (-not $env:ANDROID_NDK_HOME) { $env:ANDROID_NDK_HOME = "D:\Android\Sdk\ndk\27.2.12479018" }
    if (-not $env:TEMP) { $env:TEMP = "D:\Cache\tmp" }
    if (-not $env:TMP) { $env:TMP = "D:\Cache\tmp" }
    New-Item -ItemType Directory -Force -Path $env:TEMP | Out-Null
    $CargoBin = Join-Path $env:CARGO_HOME "bin"
    if (Test-Path $CargoBin) {
        $env:PATH = "$CargoBin;$env:PATH"
    }
}

$JniLibsDir = Join-Path $RepoRoot "apps\android\app\src\main\jniLibs"
$JavaSrcRoot = Join-Path $RepoRoot "apps\android\app\src\main\java"
$KotlinFfiDir = Join-Path $JavaSrcRoot "com\limes\android\ffi"
$UniffiConfig = Join-Path $RepoRoot "crates\lm-ffi\uniffi.toml"

Write-Host "==> [1/2] Building liblm_ffi.so (arm64-v8a, x86_64) via cargo-ndk..." -ForegroundColor Cyan
New-Item -ItemType Directory -Force -Path $JniLibsDir | Out-Null
cargo ndk -t arm64-v8a -t x86_64 -o $JniLibsDir build --release -p lm-ffi
if ($LASTEXITCODE -ne 0) {
    throw "cargo ndk build failed with exit code $LASTEXITCODE"
}

$Arm64So = Join-Path $JniLibsDir "arm64-v8a\liblm_ffi.so"
if (-not (Test-Path $Arm64So)) {
    throw "Expected native library not found: $Arm64So"
}

Write-Host "==> [2/2] Generating UniFFI Kotlin bindings to $KotlinFfiDir..." -ForegroundColor Cyan
if (Test-Path $KotlinFfiDir) {
    Remove-Item -Recurse -Force $KotlinFfiDir
}
New-Item -ItemType Directory -Force -Path $JavaSrcRoot | Out-Null
cargo run -p lm-ffi --features bindgen --bin uniffi-bindgen -- generate `
    --library $Arm64So `
    --language kotlin `
    --config $UniffiConfig `
    --no-format `
    --out-dir $JavaSrcRoot
if ($LASTEXITCODE -ne 0) {
    throw "uniffi-bindgen failed with exit code $LASTEXITCODE"
}

Write-Host "==> Built native libraries:" -ForegroundColor Green
Get-ChildItem -Recurse -Filter "liblm_ffi.so" $JniLibsDir | ForEach-Object {
    $mb = [math]::Round($_.Length / 1MB, 2)
    Write-Host ("    {0} ({1} MB)" -f $_.FullName, $mb)
}
Write-Host "==> Generated Kotlin bindings:" -ForegroundColor Green
Get-ChildItem -Recurse -Filter "*.kt" $KotlinFfiDir | ForEach-Object {
    Write-Host ("    {0}" -f $_.FullName)
}
