# Rete Android Release APK one-click build script.
# Builds stripped native .so libraries, manages a persistent keystore strictly outside the repo
# (D:\Secrets\rete-android-release.jks), compiles minified ABI-split release APKs, verifies the
# arm64-v8a APK signature, and archives it under D:\Cache\limes\releases\.
# Compatible with Windows PowerShell 5.1 and PowerShell 7+.
param(
    [string]$OutputDir = "D:\Cache\limes\releases",
    [string]$SecretsDir = "D:\Secrets",
    [switch]$SkipFfiBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$AndroidDir = Join-Path $RepoRoot "apps\android"
$AppGradlePath = Join-Path $AndroidDir "app\build.gradle.kts"
$BuildFfiScript = Join-Path $PSScriptRoot "build-android-ffi.ps1"

# Enforce D: drive caches and tool homes (never write large artifacts/caches to C:).
if (Test-Path "D:\") {
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = "D:\Cache\cargo" }
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "D:\Cache\limes\cargo-target" }
    if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = "D:\Android\Sdk" }
    if (-not $env:ANDROID_NDK_HOME) { $env:ANDROID_NDK_HOME = "D:\Android\Sdk\ndk\27.2.12479018" }
    if (-not $env:JAVA_HOME) { $env:JAVA_HOME = "D:\Android\jdk-17" }
    if (-not $env:GRADLE_USER_HOME) { $env:GRADLE_USER_HOME = "D:\Cache\gradle" }
    if (-not $env:ANDROID_USER_HOME) { $env:ANDROID_USER_HOME = "D:\Cache\android" }
    if (-not $env:TEMP) { $env:TEMP = "D:\Cache\tmp" }
    if (-not $env:TMP) { $env:TMP = "D:\Cache\tmp" }
    New-Item -ItemType Directory -Force -Path $env:TEMP, $env:GRADLE_USER_HOME, $env:ANDROID_USER_HOME | Out-Null
}

function New-RandomPassword([int]$Length = 24) {
    $alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789"
    $bytes = New-Object byte[] $Length
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    try {
        $rng.GetBytes($bytes)
    } finally {
        $rng.Dispose()
    }
    $sb = New-Object System.Text.StringBuilder $Length
    foreach ($b in $bytes) {
        [void]$sb.Append($alphabet[$b % $alphabet.Length])
    }
    return $sb.ToString()
}

function Read-CredentialsFile([string]$Path) {
    $map = @{}
    foreach ($line in (Get-Content -LiteralPath $Path -Encoding UTF8)) {
        $trimmed = $line.Trim()
        if ([string]::IsNullOrEmpty($trimmed) -or $trimmed.StartsWith("#")) { continue }
        $idx = $trimmed.IndexOf("=")
        if ($idx -gt 0) {
            $k = $trimmed.Substring(0, $idx).Trim()
            $v = $trimmed.Substring($idx + 1).Trim()
            $map[$k] = $v
        }
    }
    return $map
}

if (-not (Test-Path -LiteralPath $AppGradlePath)) {
    throw "Android app build.gradle.kts not found: $AppGradlePath"
}

$GradleContent = Get-Content -LiteralPath $AppGradlePath -Raw -Encoding UTF8
$VersionMatch = [regex]::Match($GradleContent, 'versionName\s*=\s*"([^"]+)"')
if (-not $VersionMatch.Success) {
    throw "Could not parse versionName from $AppGradlePath"
}
$VersionName = $VersionMatch.Groups[1].Value

# Resolve persistent release signing keystore strictly outside the Git repository.
$KeystorePath = if ($env:RETE_KEYSTORE_PATH) { $env:RETE_KEYSTORE_PATH } else { Join-Path $SecretsDir "rete-android-release.jks" }
$CredsPath = Join-Path $SecretsDir "rete-android-release.credentials.txt"
$KeystorePass = $env:RETE_KEYSTORE_PASSWORD
$KeyAlias = if ($env:RETE_KEY_ALIAS) { $env:RETE_KEY_ALIAS } else { "rete-release" }
$KeyPass = $env:RETE_KEY_PASSWORD

if (-not (Test-Path -LiteralPath $KeystorePath)) {
    if ($env:RETE_KEYSTORE_PATH) {
        throw "Configured RETE_KEYSTORE_PATH does not exist: $KeystorePath"
    }
    New-Item -ItemType Directory -Force -Path $SecretsDir | Out-Null
    $KeytoolExe = Join-Path $env:JAVA_HOME "bin\keytool.exe"
    if (-not (Test-Path -LiteralPath $KeytoolExe)) {
        throw "keytool.exe not found at: $KeytoolExe"
    }
    if ([string]::IsNullOrWhiteSpace($KeystorePass)) {
        $KeystorePass = New-RandomPassword 24
    }
    if ([string]::IsNullOrWhiteSpace($KeyPass)) {
        $KeyPass = $KeystorePass
    }
    Write-Host "==> Generating persistent Android release keystore at $KeystorePath..." -ForegroundColor Cyan
    & $KeytoolExe -genkeypair -noprompt `
        -keystore $KeystorePath `
        -storetype PKCS12 `
        -alias $KeyAlias `
        -keyalg RSA `
        -keysize 2048 `
        -validity 10950 `
        -storepass $KeystorePass `
        -keypass $KeyPass `
        -dname "CN=Rete Android Release, OU=Engineering, O=Limes, L=Local, S=Local, C=CN"
    if ($LASTEXITCODE -ne 0) {
        throw "keytool failed with exit code $LASTEXITCODE"
    }
    $credLines = @(
        "# Rete Android Release Keystore Credentials (KEEP OUTSIDE GIT & BACK UP SAFELY)",
        "# Losing this keystore prevents in-place APK upgrades on user devices.",
        "KEYSTORE_PATH=$KeystorePath",
        "KEYSTORE_PASSWORD=$KeystorePass",
        "KEY_ALIAS=$KeyAlias",
        "KEY_PASSWORD=$KeyPass"
    )
    Set-Content -LiteralPath $CredsPath -Value $credLines -Encoding UTF8
    Write-Host "    Saved credentials hint file to $CredsPath (never committed to Git)." -ForegroundColor DarkGray
} elseif ([string]::IsNullOrWhiteSpace($KeystorePass) -or [string]::IsNullOrWhiteSpace($KeyPass)) {
    if (-not (Test-Path -LiteralPath $CredsPath)) {
        throw "Keystore exists at $KeystorePath but passwords are not set in env vars or $CredsPath."
    }
    $creds = Read-CredentialsFile $CredsPath
    if ([string]::IsNullOrWhiteSpace($KeystorePass)) { $KeystorePass = $creds["KEYSTORE_PASSWORD"] }
    if (-not $env:RETE_KEY_ALIAS -and $creds.ContainsKey("KEY_ALIAS") -and -not [string]::IsNullOrWhiteSpace($creds["KEY_ALIAS"])) {
        $KeyAlias = $creds["KEY_ALIAS"]
    }
    if ([string]::IsNullOrWhiteSpace($KeyPass)) { $KeyPass = $creds["KEY_PASSWORD"] }
    if ([string]::IsNullOrWhiteSpace($KeystorePass) -or [string]::IsNullOrWhiteSpace($KeyPass)) {
        throw "Credentials file $CredsPath is missing KEYSTORE_PASSWORD or KEY_PASSWORD."
    }
}

$env:RETE_KEYSTORE_PATH = $KeystorePath
$env:RETE_KEYSTORE_PASSWORD = $KeystorePass
$env:RETE_KEY_ALIAS = $KeyAlias
$env:RETE_KEY_PASSWORD = $KeyPass

Write-Host "==> Building Rete Android v${VersionName} Release APK" -ForegroundColor Cyan
Write-Host "    Keystore  : $KeystorePath (alias: $KeyAlias)"
Write-Host "    OutputDir : $OutputDir"

if (-not $SkipFfiBuild) {
    Write-Host "==> [1/3] Running build-android-ffi.ps1 -ReleaseStrip..." -ForegroundColor Cyan
    & $BuildFfiScript -ReleaseStrip
} else {
    Write-Host "==> [1/3] Skipping FFI rebuild (-SkipFfiBuild)." -ForegroundColor Yellow
}

Write-Host "==> [2/3] Running Gradle assembleRelease (R8 minify + resource shrink + ABI split)..." -ForegroundColor Cyan
Push-Location $AndroidDir
try {
    & .\gradlew.bat assembleRelease
    if ($LASTEXITCODE -ne 0) {
        throw "gradlew assembleRelease failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

$ReleaseApkDir = Join-Path $AndroidDir "app\build\outputs\apk\release"
$Arm64Apk = Join-Path $ReleaseApkDir "app-arm64-v8a-release.apk"
if (-not (Test-Path -LiteralPath $Arm64Apk)) {
    throw "Expected arm64-v8a release APK not found: $Arm64Apk"
}

Write-Host "==> [3/3] Verifying signature and archiving APK..." -ForegroundColor Cyan
$BuildToolsRoot = Join-Path $env:ANDROID_HOME "build-tools"
if (Test-Path -LiteralPath $BuildToolsRoot) {
    $ApkSigner = Get-ChildItem -LiteralPath $BuildToolsRoot -Directory |
        Sort-Object Name -Descending |
        ForEach-Object { Join-Path $_.FullName "apksigner.bat" } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
    if ($ApkSigner) {
        & $ApkSigner verify --print-certs $Arm64Apk
        if ($LASTEXITCODE -ne 0) {
            throw "apksigner verification failed with exit code $LASTEXITCODE"
        }
    }
}

New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$DestApk = Join-Path $OutputDir "Rete_${VersionName}_arm64-v8a.apk"
Copy-Item -LiteralPath $Arm64Apk -Destination $DestApk -Force

$ApkInfo = Get-Item -LiteralPath $DestApk
$SizeMb = [Math]::Round($ApkInfo.Length / 1MB, 2)
$Sha256 = (Get-FileHash -LiteralPath $DestApk -Algorithm SHA256).Hash.ToLowerInvariant()

Write-Host "==> Rete Android Release APK ready!" -ForegroundColor Green
Write-Host "    APK Path : $($ApkInfo.FullName)"
Write-Host "    APK Size : $SizeMb MB ($($ApkInfo.Length) bytes)"
Write-Host "    SHA-256  : $Sha256"
