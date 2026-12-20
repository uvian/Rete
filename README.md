# Rete（Limes）— 纯离线局域网加密协作与高速文件传输工具

[![CI](https://github.com/uvian/Rete-Desktop/actions/workflows/ci.yml/badge.svg)](https://github.com/uvian/Rete-Desktop/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/uvian/Rete-Desktop?include_prereleases&label=Release)](https://github.com/uvian/Rete-Desktop/releases)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue.svg)](Cargo.toml)

**Rete**（仓库工程代号 **Limes**）是一款面向办公室 7×24 小时稳定运行的现代化、去中心化、**100% 纯离线**局域网即时通讯与高速文件传输软件（Windows 桌面端 + Android 移动端），用于替代老旧的内网通 / 飞秋类工具。

---

## 核心特性

- **100% 离线与端到端加密（E2EE）**
  - 启动、发现、聊天、文件传输、OCR 文字识别均不依赖公网服务器、云端中转或外部 CDN。
  - 双层密钥身份体系（`Ed25519` 身份/设备签名 + `X25519` 密钥协商 + `ChaCha20-Poly1305` 端到端加密）。
- **多网卡零落盘跃点穿透**
  - 基于 QUIC（`quinn`）与多网卡 UDP 发现，双宿主节点作为跨网段桥接中继（Stream `0x03`）时采用纯内存流式管道转发，绝不落盘、无法窥探密文。
- **现代办公聊天与群组协作**
  - 单聊 / 群聊、草稿持久化与会话列表预览、置顶与免打扰、消息转发/撤回/引用/表情回应、协作卡片（投票/接龙/抽签）、群公告、日历与媒体墙跳转、SQLite WAL + FTS5 全文检索。
- **GB 级文件与文件夹高速传输**
  - 分片传输、BLAKE3 完整性校验、`.part` 临时文件校验通过后原子重命名、断点续传与秒传；Android 端默认按需拉取阈值（20 MB），避免大文件自动占满手机空间。
- **桌面端效率工作台（Windows）**
  - **Headless Core + Thin UI**：关闭主窗退至托盘时销毁 WebView2 释放渲染内存，Rust 核心引擎低占用常驻后台。
  - **Win32 原生截图与桌面贴图**：窗口智能吸附、滚动长截屏、5 种矢量标注、无边框置顶贴图与离线 PP-OCRv4 文字识别。
  - **局域网协作工具**：跨设备剪贴板历史、常用短语、局域网文件共享柜、**扫码传文件（WebShare，兼容 iPhone/任意浏览器零安装互传）**。
  - **一键网络与系统运维**：内置 Windows 防火墙规则与网络配置（公用/专用）诊断及 UAC 一键配置；默认只读监测局域网时钟偏移，提供分级单向防漂移 SNTP 校时。
- **跨端协同（Desktop ↔ Android）**
  - 纯离线二维码扫码绑定同账号设备，支持剪贴板互推、头像与在线状态同步、应用锁、明暗/跟随系统主题切换。

---

## 仓库架构

```text
.
├── crates/                     # Rust 核心引擎（Headless Core，严禁 UI 耦合）
│   ├── lm-proto/               # Postcard 线协议帧、版本与能力位契约
│   ├── lm-crypto/              # Ed25519 / X25519 / ChaCha20-Poly1305 / BLAKE3
│   ├── lm-storage/             # SQLite WAL + FTS5 持久化、CAS 缓存与原子落盘
│   ├── lm-net/                 # 多网卡发现、QUIC 连接池、Stream 0x03 零落盘中继
│   ├── lm-ocr/                 # 纯离线 ONNX Runtime（PP-OCRv4）识别引擎
│   ├── lm-core/                # 统一异步核心引擎、事件总线、校时与共享服务
│   └── lm-ffi/                 # UniFFI 桥接层（为 Android Kotlin 提供原生绑定）
├── apps/
│   ├── desktop/                # Windows 桌面端（Tauri v2 + React + TypeScript + Win32）
│   └── android/                # Android 原生客户端（Kotlin + Jetpack Compose）
├── tools/cli-node/             # 无头 CLI 节点与离线发版清单签名工具
├── packaging/inno/             # Windows Inno Setup 7 简体中文安装向导脚本
├── scripts/                    # 验收门禁、FFI 编译、Windows/Android 一键打包脚本
├── docs/                       # 架构大纲、协议契约、Schema 与环境配置文档
└── .github/workflows/          # GitHub Actions CI 门禁与 Tag 自动发版工作流
```

---

## 开发与验收门禁

### 环境要求

- **Rust**：Stable（Edition 2024），含 `rustfmt`、`clippy`
- **桌面端**：Node.js 20+、`pnpm`、Windows 10/11、Inno Setup 7（用于打安装向导）
- **Android 端**：JDK 17、Android SDK（API 35）、Android NDK `27.2.12479018`、`cargo-ndk`、`aarch64-linux-android` Rust target

> Windows 本地开发默认将 Cargo / pnpm / Gradle 缓存与构建产物收拢至 `D:\Cache\...`，详见 [AGENTS.md](AGENTS.md) 与 [docs/06-environment-and-models.md](docs/06-environment-and-models.md)。

### 验收门禁命令

```powershell
# 1. Rust Workspace 门禁（fmt + clippy -D warnings + test）
powershell -ExecutionPolicy Bypass -File scripts/verify.ps1

# 2. 桌面端类型检查、前端构建与 Rust 校验
pnpm --dir apps/desktop typecheck
pnpm --dir apps/desktop build
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml

# 3. Android 单元测试与 Debug 构建
cd apps/android
.\gradlew.bat testDebugUnitTest assembleDebug
```

---

## 本地打包与 GitHub 同步发版

### 1. 本地一键打包（产物输出至 `D:\Cache\limes\releases\`）

```powershell
# Windows x64 安装包（Rete_<version>_x64-setup.exe）
powershell -ExecutionPolicy Bypass -File scripts/build-installer.ps1

# Android arm64-v8a 正式签名版 APK（Rete_<version>_arm64-v8a.apk）
powershell -ExecutionPolicy Bypass -File scripts/build-android-apk.ps1
```

### 2. 推送代码并触发 GitHub Actions 自动发版

本项目已配置两套 GitHub Actions 工作流：

- **持续集成（[.github/workflows/ci.yml](.github/workflows/ci.yml)）**：每次推送到 `main` 或发起 PR 时自动运行 Rust 门禁、桌面端前端/Rust 检查与 Android 单元测试。
- **自动发版（[.github/workflows/release.yml](.github/workflows/release.yml)）**：推送 `v*` 版本标签（或在 GitHub Actions 页面手动触发 `workflow_dispatch`）后，自动构建 Windows x64 安装包、Android `arm64-v8a` APK 及 `SHA256SUMS.txt` 并创建 GitHub Release。

本地验证构建通过后，按以下步骤同步代码并发布新版本：

```powershell
# 1. 推送最新代码到 main
git push origin main

# 2. 打版本标签并推送，自动触发 Release 工作流
git tag v0.1.0
git push origin v0.1.0
```

> 若要更新版本号，请先同步修改 `Cargo.toml`、`apps/desktop/package.json`、`apps/desktop/src-tauri/Cargo.toml`、`apps/desktop/src-tauri/tauri.conf.json` 与 `apps/android/app/build.gradle.kts` 中的版本号后提交，再打对应 `v<version>` 标签。

### 3. 可选：配置 Android 正式签名 Secrets（保证云端与本地 APK 可无缝覆盖升级）

为避免私钥进入仓库，`release.yml` 支持通过 GitHub Repository Secrets 注入正式签名密钥（可在 **Settings → Secrets and variables → Actions** 中配置）：

| Secret 名称 | 说明 |
| :--- | :--- |
| `RETE_KEYSTORE_BASE64` | 本机 `D:\Secrets\rete-android-release.jks` 的 Base64 编码字符串 |
| `RETE_KEYSTORE_PASSWORD` | Keystore 密码 |
| `RETE_KEY_ALIAS` | 密钥别名（默认 `rete-release`） |
| `RETE_KEY_PASSWORD` | 密钥密码 |

生成 `RETE_KEYSTORE_BASE64` 的 PowerShell 命令（请勿将输出写入仓库内任何文件）：

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("D:\Secrets\rete-android-release.jks")) | Set-Clipboard
```

> 若暂未配置上述 Secrets，`release.yml` 会自动降级输出带调试签名的 `Rete_<version>_arm64-v8a-debug.apk`（不会中断 Windows 安装包发版，也不会发布无法安装的未签名包）。

---

## 开源许可

本项目采用双许可协议：**MIT OR Apache-2.0**。
