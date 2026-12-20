# Rete

[![CI](https://github.com/uvian/Rete/actions/workflows/ci.yml/badge.svg)](https://github.com/uvian/Rete/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/uvian/Rete?include_prereleases&label=Release)](https://github.com/uvian/Rete/releases)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue.svg)](Cargo.toml)

纯离线、去中心化的局域网即时通讯与文件传输工具，支持 Windows 桌面端和 Android 客户端。无需搭建服务器，也不依赖外部网络，开机即自动发现同一内网中的设备。

## 功能概览

- **端到端加密与纯离线运行**：使用 Ed25519 / X25519 / ChaCha20-Poly1305 完成设备认证与点对点加密；所有消息、文件、离线 OCR 均在本地处理，不连公网。
- **跨网段跃点转发**：双网卡电脑可作为中继节点打通隔离网段，转发过程仅走内存流，不落盘、不解密。
- **聊天与协作**：支持单聊、群聊、草稿保存、消息置顶与免打扰、转发、撤回、引用、表情回应、投票/接龙/抽签卡片、媒体与日历定位、SQLite FTS5 全文搜索。
- **大文件与多端按需下载**：支持文件/文件夹分片传输、BLAKE3 校验、`.part` 断点续传与秒传。同一账号登录多台设备时，文件优先发往在线桌面端；其余设备收到文件卡片后可按需拉取，即使原发送方离线，也可直接从自己已接收的电脑拉取。
- **同账号多设备协同**：支持主电脑生成一次性二维码或配对码，供手机扫码或另一台电脑粘贴绑定，自动同步聊天记录、资料与剪贴板。
- **桌面端实用工具**：
  - 原生 Win32 透明截图、滚动长截屏、标注、桌面置顶贴图与离线 PP-OCRv4 识字
  - 剪贴板历史、常用短语、局域网共享文件柜
  - 临时扫码传文件（内嵌局域网网页，iPhone 或任意设备扫码即可互传）
  - Windows 防火墙与网络配置（公用/专用）检测及一键配置
  - 局域网时钟偏移只读监测与分级 SNTP 手动校时
  - 关闭主窗退至托盘时释放 WebView2 内存，核心引擎低占用后台常驻

## 安装使用

直接前往 [Releases](https://github.com/uvian/Rete/releases) 下载对应平台的安装包：

- **Windows（x64）**：`Rete_<version>_x64-setup.exe`
- **Android（arm64-v8a）**：`Rete_<version>_arm64-v8a.apk`

## 目录结构

```text
crates/              Rust 核心层（协议、加密、SQLite 存储、QUIC 网络、离线 OCR、UniFFI）
apps/desktop/        Windows 桌面端（Tauri v2 + React + TypeScript + Win32 原生窗口）
apps/android/        Android 客户端（Kotlin + Jetpack Compose）
tools/cli-node/      命令行节点与离线更新清单签名工具
packaging/inno/      Windows Inno Setup 7 安装向导脚本
scripts/             本地校验、FFI 编译与打包脚本
docs/                架构与协议设计文档
```

## 从源码构建

### 环境要求

- **Rust**：Stable（Edition 2024），含 `rustfmt`、`clippy`
- **Windows 桌面端**：Node.js 20+、`pnpm`、Windows 10/11、Inno Setup 7（打包安装程序）
- **Android 客户端**：JDK 17、Android SDK（API 35）、Android NDK `27.2.12479018`、`cargo-ndk`、`aarch64-linux-android` target

### 测试与校验

```bash
# Rust 核心工作区
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

```bash
# 桌面端前端与 Tauri Rust 层
pnpm --dir apps/desktop install --frozen-lockfile
pnpm --dir apps/desktop typecheck
pnpm --dir apps/desktop build
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

```bash
# Android 单元测试
cd apps/android
./gradlew testDebugUnitTest assembleDebug
```

### 本地打包（Windows）

```powershell
# 构建 Windows x64 安装包
powershell -ExecutionPolicy Bypass -File scripts/build-installer.ps1

# 构建 Android arm64-v8a 正式签名 APK
powershell -ExecutionPolicy Bypass -File scripts/build-android-apk.ps1
```

## 自动构建与发版

仓库配置了两组 GitHub Actions 工作流：

- **[CI](.github/workflows/ci.yml)**：推送至 `main` 或发起 PR 时自动跑 Rust、桌面端与 Android 单元测试。
- **[Release](.github/workflows/release.yml)**：推送 `v*` 标签（或在 Actions 页面手动触发）时自动编译 Windows 安装包、Android APK 与 `SHA256SUMS.txt`，并创建对应的 GitHub Release。

发版示例：

```bash
git push origin main
git tag v0.1.0
git push origin v0.1.0
```

如需在 GitHub Actions 中使用自有正式证书签名 Android APK，可在仓库 **Settings → Secrets and variables → Actions → Repository secrets** 中配置：

- `RETE_KEYSTORE_BASE64`：签名证书文件（`.jks` / `.p12`）的 Base64 编码
- `RETE_KEYSTORE_PASSWORD`：Keystore 密码
- `RETE_KEY_ALIAS`：密钥别名
- `RETE_KEY_PASSWORD`：密钥密码

未配置时，发版工作流会自动回退输出带调试签名的 `Rete_<version>_arm64-v8a-debug.apk`。

## 许可证

采用 MIT / Apache-2.0 双许可，详见 [LICENSE](LICENSE)。
