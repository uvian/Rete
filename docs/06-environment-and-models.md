# 06. 开发环境与离线 OCR 模型配置指南

本指南面向 **Windows 11 主力工作站**，覆盖 Rust 核心引擎、Tauri v2 桌面端、Android 原生交叉编译以及纯离线 OCR 模型部署。

## 1. 基础编译环境（Windows 11）

### 1.1 Rust 工具链与 C++ 构建工具
1. 安装 **Visual Studio Build Tools 2022**，勾选工作负载：**使用 C++ 的桌面开发**（含 MSVC v143 与 Windows 11 SDK）。
2. 安装 **Rustup**（MSVC 工具链），并添加常用组件与 Android 交叉编译目标：
   ```powershell
   rustup default stable-x86_64-pc-windows-msvc
   rustup component add rustfmt clippy
   # Phase 3 (Android) 时再安装也可：
   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
   ```
3. 安装辅助 CLI：
   ```powershell
   cargo install cargo-ndk
   ```

### 1.2 桌面端环境（Tauri v2）
1. **Node.js 20 LTS / 22 LTS** + **pnpm**（`corepack enable && corepack prepare pnpm@latest --activate`）。
2. **Microsoft Edge WebView2 Runtime**（Windows 11 已自带，无需额外安装）。
3. Tauri v2 CLI（建议安装在 `apps/desktop` 的 `devDependencies` 中，避免全局版本漂移）。

### 1.3 安卓端环境（Phase 3 / Session 8 需要）
1. 安装 **JDK 17**（推荐使用 Temurin 17，或复用 Android Studio 内置 `jbr` 并加入 `JAVA_HOME`/PATH）。
2. 安装 **Android Studio**（或命令行 SDK Tools），安装：
   - Android SDK Platform 34 / 35
   - **Android NDK r27+**（配置环境变量 `ANDROID_NDK_HOME`，例如本机已安装：`D:\Android\Sdk\ndk\27.2.12479018`）
3. 安装 `cargo-ndk` 并编译 Rust 核心库为安卓 `.so`：
   ```powershell
   cargo install cargo-ndk
   cargo ndk -t arm64-v8a -o apps/android/app/src/main/jniLibs build --release -p lm-ffi
   ```

### 1.4 Windows 磁盘与缓存路径统一规划（全量落盘 D 盘）
为避免 Rust 编译产物、Gradle 与前端依赖撑爆系统盘，本工作站将所有工具与构建缓存统一收拢至 D 盘：
- **Rust / Cargo**：`CARGO_HOME = D:\Cache\cargo`（`cargo install` 工具自动装入 `D:\Cache\cargo\bin`）、Limes 编译输出 `D:\Cache\limes\cargo-target`（由仓库内 `.gitignore` 忽略的 `.cargo/config.toml` 及 `scripts/verify.ps1` 兜底生效）。
- **Node / pnpm / npm**：`PNPM_HOME = D:\Cache\pnpm\home`、`pnpm store` 位于 `D:\.pnpm-store`、`cache/state` 位于 `D:\Cache\pnpm\{cache,state}`、`npm_config_cache = D:\Cache\npm`。
- **Android / JDK / Gradle**：`JAVA_HOME = D:\Android\jdk-17`、`ANDROID_HOME = D:\Android\Sdk`、`ANDROID_NDK_HOME = D:\Android\Sdk\ndk\27.2.12479018`、`GRADLE_USER_HOME = D:\Cache\gradle`、`ANDROID_USER_HOME = D:\Cache\android`。
- **OCR 模型与开发数据**：`ORT_CACHE_DIR = D:\Cache\limes\ort`，本地联调数据目录默认 `D:\LimesData`。

### 1.5 Windows 防火墙与内网联调说明
- 局域网发现（UDP `47681`）与 QUIC 传输（UDP `47682`）在首次启动或两台电脑联调时可能触发 Windows Defender 防火墙入站拦截。开发期建议为 `cli-node.exe` / `limes.exe` 放行专用网络（Private）UDP 入站规则；桌面端正式安装包（Session 6 NSIS/WiX）应自动注册防火墙入站规则。

---

## 2. 离线 OCR 模型配置（RapidOCR / PP-OCRv4 ONNX）

为了做到**100% 离线、不依赖 Python 环境、极小体积与毫秒级响应**，`lm-ocr` 采用 Rust 的 `ort`（ONNX Runtime v2，锁定具体预发布或稳定版本，仅在 Session 7A 启用以避免 Session 0–6 构建期额外拉取 ONNX Runtime 二进制）加载开源的 **PP-OCRv4 Mobile ONNX** 模型。

### 2.1 所需模型文件清单（总计约 15–18MB）

从开源 RapidOCR / PaddleOCR ONNX 发布源下载以下 4 个文件，放置于 `assets/models/ocr/` 目录（**模型文件不提交到 Git，由安装包打包或脚本拉取**）：

| 文件名 | 用途 | 约占体积 |
| :--- | :--- | :--- |
| `ch_PP-OCRv4_det_infer.onnx` | 文本区域检测（中英文通用） | ~4.5 MB |
| `ch_ppocr_mobile_v2.0_cls_infer.onnx` | 文字方向分类（0°/180° 纠偏，可选） | ~0.6 MB |
| `ch_PP-OCRv4_rec_infer.onnx` | 文本行识别（中英文、数字、符号） | ~10.8 MB |
| `ppocr_keys_v1.txt` | 字符字典表（约 6623 个常用中英文字符） | ~30 KB |

### 2.2 推荐推理参数与防卡顿配置

办公电脑硬件参差不齐，`lm-ocr` 初始化 ONNX Runtime Session 时必须遵守以下约束：
- **执行后端（Execution Provider）**：默认使用 **CPU Execution Provider**（零显卡驱动兼容问题，兼容集显/老旧办公机）；可选在高级设置中开启 DirectML 加速。
- **线程数限制**：`intra_op_num_threads` 默认设为 `min(4, physical_cores / 2)`，避免截图识别瞬间把同事的 CPU 跑满卡顿。
- **按需懒加载与空闲释放**：软件启动时**不加载 OCR 模型**（零常驻内存）；首次点击截图 OCR 时懒加载模型，若连续 10 分钟未使用 OCR，自动释放 Session 回收约 60–90MB 推理内存。

### 2.3 模型完整性校验
在 `templates/limes.toml` 中配置模型目录路径，软件加载前检查 4 个文件是否存在；若缺失则优雅降级（隐藏或灰显 OCR 按钮并提示下载模型包），绝不影响聊天与文件传输主流程。
