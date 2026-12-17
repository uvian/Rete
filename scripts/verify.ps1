# Limes Windows 验收门禁脚本（兼容 Windows PowerShell 5.1 与 PowerShell 7+）
$ErrorActionPreference = "Stop"

# 若本机存在 D 盘且未显式指定缓存环境变量，默认收拢至 D:\Cache 避免占用系统盘
if (Test-Path "D:\") {
    if (-not $env:CARGO_HOME) { $env:CARGO_HOME = "D:\Cache\cargo" }
    if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "D:\Cache\limes\cargo-target" }
    if (-not $env:ORT_CACHE_DIR) { $env:ORT_CACHE_DIR = "D:\Cache\limes\ort" }
}

function Invoke-Gate {
    param(
        [string]$Label,
        [scriptblock]$Command
    )
    Write-Host "==> $Label" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Host "==> FAILED: $Label (exit code: $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

Invoke-Gate "[1/3] Checking Rust formatting..." { cargo fmt --all -- --check }
Invoke-Gate "[2/3] Running Clippy (warnings as errors)..." { cargo clippy --workspace --all-targets -- -D warnings }
Invoke-Gate "[3/3] Running Workspace Tests..." { cargo test --workspace }

Write-Host "==> All Limes verification gates PASSED." -ForegroundColor Green
