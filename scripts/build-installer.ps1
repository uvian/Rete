# Rete Windows x64 一键打包脚本（Tauri Release + Inno Setup 7 简体中文安装向导）
# 兼容 Windows PowerShell 5.1 与 PowerShell 7+
param(
    [string]$OutputDir = "D:\Cache\limes\releases",
    [string]$IsccPath = "D:\Software\Inno Setup 7\ISCC.exe",
    [string]$SignKey = "",
    [switch]$RequireOfficialKey,
    [string]$MinVersion = "0.1.0",
    [string]$Changelog = "Rete Windows 桌面端正式安装包",
    [switch]$SkipFrontendBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$DesktopDir = Join-Path $RepoRoot "apps\desktop"
$TauriConfPath = Join-Path $DesktopDir "src-tauri\tauri.conf.json"
$IssPath = Join-Path $RepoRoot "packaging\inno\Rete.iss"

# 若本机存在 D 盘且未显式指定缓存环境变量，统一收拢至 D 盘避免占用 C 盘
if (Test-Path "D:\") {
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = "D:\Cache\cargo" }
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "D:\Cache\limes\cargo-target" }
    if (-not $env:ORT_CACHE_DIR) { $env:ORT_CACHE_DIR = "D:\Cache\limes\ort" }
    if (-not $env:PNPM_HOME) { $env:PNPM_HOME = "D:\Cache\pnpm\home" }
    if (-not $env:npm_config_cache) { $env:npm_config_cache = "D:\Cache\npm" }
}

if (-not (Test-Path -LiteralPath $TauriConfPath)) {
    throw "未找到 tauri.conf.json: $TauriConfPath"
}
if (-not (Test-Path -LiteralPath $IssPath)) {
    throw "未找到 Inno Setup 脚本: $IssPath"
}

$TauriConf = Get-Content -LiteralPath $TauriConfPath -Raw -Encoding UTF8 | ConvertFrom-Json
$AppVersion = [string]$TauriConf.version
if ([string]::IsNullOrWhiteSpace($AppVersion)) {
    throw "未能从 tauri.conf.json 读取版本号"
}

# 定位 Inno Setup 7 编译器（优先使用 D:\Software\Inno Setup 7\ISCC.exe）
$ResolvedIscc = $IsccPath
if (-not (Test-Path -LiteralPath $ResolvedIscc)) {
    $Cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
    if ($Cmd) {
        $ResolvedIscc = $Cmd.Source
    } else {
        throw "未找到 Inno Setup 7 编译器 ISCC.exe（已检查: $IsccPath 与 PATH）"
    }
}

# 可移植查找简体中文语言包（优先使用仓库内置语言包，回退到 Inno Setup 安装目录）
$RepoChineseIsl = Join-Path $RepoRoot "packaging\inno\Languages\ChineseSimplified.isl"
$IsccDir = Split-Path -Parent $ResolvedIscc
$CompilerChineseIsl = Join-Path $IsccDir "Languages\ChineseSimplified.isl"
$ChineseIsl = if (Test-Path -LiteralPath $RepoChineseIsl) {
    $RepoChineseIsl
} elseif (Test-Path -LiteralPath $CompilerChineseIsl) {
    $CompilerChineseIsl
} else {
    throw "未找到 Inno Setup 简体中文语言包（已检查: $RepoChineseIsl 与 $CompilerChineseIsl）"
}

$OutputBaseFilename = "Rete_${AppVersion}_x64-setup"
$FinalInstallerPath = Join-Path $OutputDir "${OutputBaseFilename}.exe"
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $RepoRoot "target" }
$ReleaseExePath = Join-Path $TargetDir "release\limes-desktop.exe"

Write-Host "==> 准备构建 Rete v${AppVersion} Windows x64 安装包" -ForegroundColor Cyan
Write-Host "    仓库根目录 : $RepoRoot"
Write-Host "    Inno 编译器: $ResolvedIscc"
Write-Host "    输出目录   : $OutputDir"

Push-Location $DesktopDir
try {
    if (-not $SkipFrontendBuild) {
        Write-Host "==> [1/3] 构建桌面端前端（pnpm build）..." -ForegroundColor Cyan
        & pnpm build
        if ($LASTEXITCODE -ne 0) {
            throw "pnpm build 失败 (exit code: $LASTEXITCODE)"
        }
    } else {
        Write-Host "==> [1/3] 跳过独立 pnpm build（由 tauri build 接管）" -ForegroundColor Yellow
    }

    Write-Host "==> [2/3] 清理旧的 limes-desktop 资源缓存并编译 Release 可执行文件..." -ForegroundColor Cyan
    $ReleaseBuildRoot = Join-Path $TargetDir "release\build"
    $ReleaseFpRoot = Join-Path $TargetDir "release\.fingerprint"
    $StalePaths = @()
    # Cargo 新版 build-dir 布局（release\build\limes-desktop）
    $NewLayoutDir = Join-Path $ReleaseBuildRoot "limes-desktop"
    if (Test-Path -LiteralPath $NewLayoutDir) {
        $StalePaths += $NewLayoutDir
    }
    # Cargo 经典布局（release\build\limes-desktop-* 与 release\.fingerprint\limes-desktop-*）
    if (Test-Path -LiteralPath $ReleaseBuildRoot) {
        Get-ChildItem -LiteralPath $ReleaseBuildRoot -Directory -Filter "limes-desktop-*" -ErrorAction SilentlyContinue |
            ForEach-Object { $StalePaths += $_.FullName }
    }
    if (Test-Path -LiteralPath $ReleaseFpRoot) {
        Get-ChildItem -LiteralPath $ReleaseFpRoot -Directory -Filter "limes-desktop-*" -ErrorAction SilentlyContinue |
            ForEach-Object { $StalePaths += $_.FullName }
    }
    if (Test-Path -LiteralPath $ReleaseExePath) {
        $StalePaths += $ReleaseExePath
    }
    foreach ($p in $StalePaths) {
        Write-Host "    移除旧产物: $p" -ForegroundColor DarkGray
        Remove-Item -LiteralPath $p -Recurse -Force -ErrorAction SilentlyContinue
    }

    & pnpm tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) {
        throw "pnpm tauri build --no-bundle 失败 (exit code: $LASTEXITCODE)"
    }
} finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $ReleaseExePath)) {
    throw "未找到编译后的 Release 可执行文件: $ReleaseExePath"
}

New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null

Write-Host "==> [3/3] 使用 Inno Setup 7 编译简体中文现代安装向导..." -ForegroundColor Cyan
& $ResolvedIscc `
    "/DMyAppVersion=$AppVersion" `
    "/DSourceExe=$ReleaseExePath" `
    "/DOutputDir=$OutputDir" `
    "/DOutputBaseFilename=$OutputBaseFilename" `
    "/DChineseIslFile=$ChineseIsl" `
    $IssPath
if ($LASTEXITCODE -ne 0) {
    throw "ISCC.exe 编译安装向导失败 (exit code: $LASTEXITCODE)"
}

if (-not (Test-Path -LiteralPath $FinalInstallerPath)) {
    throw "编译完成但未在预期位置找到安装包: $FinalInstallerPath"
}

$InstallerInfo = Get-Item -LiteralPath $FinalInstallerPath
$SizeMb = [Math]::Round($InstallerInfo.Length / 1MB, 2)
$Sha256 = (Get-FileHash -LiteralPath $FinalInstallerPath -Algorithm SHA256).Hash.ToLowerInvariant()

Write-Host "==> 安装包打包完成！" -ForegroundColor Green
Write-Host "    输出文件 : $($InstallerInfo.FullName)"
Write-Host "    文件大小 : $SizeMb MB ($($InstallerInfo.Length) bytes)"
Write-Host "    SHA-256  : $Sha256"

if (-not [string]::IsNullOrWhiteSpace($SignKey)) {
    if (-not (Test-Path -LiteralPath $SignKey)) {
        throw "指定的签名私钥文件不存在: $SignKey"
    }
    $ManifestOut = Join-Path $OutputDir "${OutputBaseFilename}.rete-release.json"
    Write-Host "==> [可选] 使用正式发布者私钥签名并校验 .rete-release.json 清单..." -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        & cargo build --release -p cli-node
        if ($LASTEXITCODE -ne 0) {
            throw "编译 cli-node 失败 (exit code: $LASTEXITCODE)"
        }
        $CliNodeExe = Join-Path $TargetDir "release\cli-node.exe"
        $SignArgs = @(
            "sign-release",
            "--key", $SignKey,
            "--file", $FinalInstallerPath,
            "--version", $AppVersion,
            "--min-version", $MinVersion,
            "--platform", "windows-x86_64",
            "--changelog", $Changelog,
            "--out", $ManifestOut
        )
        if ($RequireOfficialKey) {
            $SignArgs += "--require-official-key"
        }
        & $CliNodeExe @SignArgs
        if ($LASTEXITCODE -ne 0) {
            throw "cli-node sign-release 签名校验失败 (exit code: $LASTEXITCODE)"
        }
    } finally {
        Pop-Location
    }
    Write-Host "    签名清单 : $ManifestOut" -ForegroundColor Green
}
