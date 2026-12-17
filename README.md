# Limes — 去中心化局域网办公通讯与文件传输系统（Spec Kit）

**Limes**（拉丁语：边界通道 / 稳固防线）是一款面向办公室 7×24 小时长期稳定运行的现代化去中心化局域网通讯与文件传输软件，旨在全面替代老旧的“内网通 / 飞秋”类工具。

本规格包专为 **Antigravity（Agy）** 正式推进开发而整理，包含冻结的架构契约、网络与跃点穿透协议、数据库 Schema、UI 与效率套件规范、分阶段 Session 执行卡片以及完整的开发与离线 OCR 模型环境配置。

## 核心技术路线（已锁定）

- **架构模式**：Headless Core + Thin UI（桌面端最小化到托盘即销毁 WebView2，后台核心常驻内存约 10–20MB，传文件与中继转发不受界面影响）。
- **核心引擎**：Rust（`tokio` + `quinn` QUIC + `ed25519-dalek` / `x25519-dalek` + `blake3` + SQLite WAL/FTS5 + `ort` 离线 OCR）。
- **桌面端**：Windows Tauri v2（React + TypeScript + Vite + Tailwind CSS + Lucide + `@tanstack/react-virtual`）+ 纯 Win32 原生透明窗口（截图选区、滚动长截屏与桌面贴图）。
- **移动端**：原生 Android Kotlin（Jetpack Compose）通过 `UniFFI` 直接调用 Rust 核心库。
- **核心特性**：多网卡双宿主零落盘跃点穿透（E2EE）、异设备同账号扫码配对、GB 级文件/文件夹分片断点续传与秒传、隐藏窗口截图 + 贴图 + 纯离线 OCR、iOS 扫码局域网临时网页互传兜底。

## 规格包目录说明

| 文件路径 | 用途说明 |
| :--- | :--- |
| `AGENTS.md` | **交给 Antigravity 的工程宪法**：红线约束、每次 Session 范围限制、验收门禁与视觉基调 |
| `docs/01-architecture-outline.md` | 总体架构大纲、Monorepo Workspace 分层与 7×24 长期稳定性设计 |
| `docs/02-protocol-and-relay-spec.md` | 双层密钥身份、多网卡发现、TTL=1 Gossip 跃点穿透、QUIC 多路流与 E2EE 协议契约 |
| `docs/03-storage-and-schema.md` | SQLite WAL+FTS5 完整表结构、CAS 媒体缓存、可读归档目录与 `.part` 断点续传规范 |
| `docs/04-ui-and-productivity-spec.md` | 桌面/安卓 UI 规范、截图/贴图/离线 OCR、跨端剪贴板、Android Share Sheet 与 iOS 网页兜底 |
| `docs/05-roadmap-and-milestones.md` | **分阶段推进文档**：拆分为 Session 0–8，每次仅聚焦 1–2 个 crate 并附 `git commit` 检查点 |
| `docs/06-environment-and-models.md` | Windows 11 + Android 编译环境配置与 RapidOCR/PP-OCRv4 离线 ONNX 模型部署指南 |
| `templates/Cargo.toml.template` | Rust Workspace 根 `Cargo.toml` 模板（可直接重命名为 `Cargo.toml` 落地仓库） |
| `templates/limes.toml` | 运行时与离线 OCR 模型配置文件模板 |
| `scripts/verify.ps1` | Windows 端自动化验收门禁脚本（`fmt` + `clippy` + `test`） |
| `scripts/verify.sh` | Linux/macOS/CI 端自动化验收门禁脚本 |

## 交给 Antigravity 启动建议

1. 新建仓库 `limes`，先将本压缩包内容整体放入仓库根目录并执行首次 `git commit`（先固化静态契约，再写代码）。
2. 按 `docs/05-roadmap-and-milestones.md` 中的 **Session 0 → Session 8** 顺序，每次开启**全新 Session**，只指派当前 Session 对应的 1–2 个 crate。
3. 每次 Session 结束必须跑通 `scripts/verify.ps1`（或 `scripts/verify.sh`）并提交独立 `git commit`，避免上下文稀释与编译抖动。
