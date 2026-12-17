# AGENTS.md — Antigravity (Agy) 工程执行宪法

本文件定义了 **Limes** 项目的不可妥协工程红线、会话推进纪律与验收标准。任何 AI 编程代理在修改本仓库代码前必须完整遵守。

## 1. 核心架构红线（不可违背）

1. **Headless Core 与 Thin UI 严格解耦**：
   - 所有网络发现、QUIC 传输、跃点中继、加密解密、SQLite 持久化、断点续传、文件哈希计算必须全部封装在 `crates/*` 中。
   - `apps/desktop`（Tauri 前端）与 `apps/android`（Kotlin UI）**严禁**包含网络 Socket、加密算法或直接操作 SQLite 的逻辑，只能通过 `lm-core` 暴露的命令与事件流交互。
2. **中继转发零落盘 & 端到端加密（E2EE）**：
   - 双网卡桥接节点在转发跨网段流量（Stream `0x03`）时，**严禁**将文件内容写入桥接节点的磁盘，必须使用内存流式管道（如 `tokio::io::copy_bidirectional`）。
   - 端到端消息和文件流必须在发送端与最终接收端之间完成加密，桥接节点只能看到加密字节流和路由头。
3. **无外部网络依赖（100% 离线可用）**：
   - 软件启动、发现、聊天、文件传输、OCR 文字识别均不得依赖任何公网 API、云端服务器或外部 CDN 资源。
4. **磁盘与内存保护红线**：
   - 桌面端关闭主窗口最小化到托盘时，必须销毁 WebView2 实例释放渲染内存，核心引擎继续在托盘后台运行。
   - 接收大文件时必须先写入 `<filename>.part` 临时文件，全部 chunk 校验（BLAKE3）通过后再执行原子重命名，绝不在归档目录留下半成品损坏文件。
   - 移动端（Android）严禁自动下载超过阈值（默认 20MB）的大文件本体，只同步元数据卡片，由用户手动触发拉取。
5. **禁止引入阻塞主线程与 panic**：
   - `crates/*` 生产代码中禁止对不可信网络输入使用 `.unwrap()` 或 `.expect()`；所有协议解析错误必须返回强类型错误并记录结构化日志（`tracing`）。

## 2. 会话推进纪律（防上下文稀释）

- **单次会话仅聚焦 1–2 个 crate 或 1 个独立子模块**：严格遵循 `docs/05-roadmap-and-milestones.md` 中的 Session 划分，不要在单次会话中跨阶段大面积改写代码。
- **先契约、后实现、再测试**：先核对 `docs/02-protocol-and-relay-spec.md` 与 `docs/03-storage-and-schema.md` 中的字段定义，确保与既有协议兼容后再动手。
- **修复问题沿调用链彻底排查**：遇到测试失败或集成 Bug 时，先编写最小复现测试，并顺着调用链排查同类隐患，不要只打表面补丁。
- **检查点提交**：每个 Session 完成并跑通验收门禁后，提醒或整理清晰的 `git commit` 提交说明。

## 3. UI 与视觉设计基调（桌面端 & 安卓端 — 不可违背的用户体验铁律）

- **用户视角铁律**：一切界面、弹窗、工具栏、设置面板的功能排布与按钮组织，**必须严格从真实办公使用者的操作直觉、视线流与高频路径出发**；**严禁**出现按钮排列杂乱无章、图标难看或风格割裂、间距异常/拥挤/失衡、文字重叠截断、对齐错位等任何视觉粗糙问题。
- **风格定位**：明亮、干净、端庄、高可读性的现代办公工具美学（支持明暗双色，默认精致浅色模式，沉稳 Slate/Indigo 中性色系）。
- **硬性排版与图标纪律**：
  - 全站严格遵守 **4px / 8px 空间网格**（统一组件高度、内边距与分组间距），同排控件基线与中心像素级对齐。
  - **单一图标族**：桌面端统一使用 `Lucide` 线性图标（统一 `1.75px` 描边、标准 `16/18/20px` 尺寸）；安卓端统一使用 `Material Symbols Rounded`；截图原生工具栏采用矢量抗锯齿绘制（`tiny-skia`）。严禁混用多套风格图标或用粗糙 Emoji 充当功能图标。
  - **信息克制与逻辑分组**：每个操作区最多 1 个主色强调按钮（Primary），功能按逻辑分组并以轻量分隔线隔开，低频项收入“更多”菜单，每个纯图标按钮必须具备 Hover 反馈与带快捷键说明的 Tooltip。
  - **严禁**：过于简陋的原生毛坯风、过度花哨的高饱和配色、二次元/游戏化装饰元素。
- **桌面端性能与原生窗口**：聊天长列表必须使用虚拟滚动（Virtual List）；截图选区（含滚动长截屏与全套标注）和屏幕贴图（Pin to Screen）必须使用纯 Win32 原生透明窗口（`windows` + `tiny-skia`），不得每张贴图新建一个 WebView2。
- **UI 交付视觉自检**：所有涉及 UI 或原生窗口的改动，在宣告完成前必须实际渲染核查明暗主题、不同窗口尺寸与 DPI 缩放下的布局、间距、图标与文字完整性，存在视觉瑕疵必须即时修复。

## 4. 开发环境与磁盘路径纪律（严禁占用 C 盘）

- 所有开发期工具安装、包管理器缓存、编译产物、模型缓存与运行测试数据**一律放置于 D 盘**（严禁向 C 盘写入新的大型构建产物或工具缓存）：
  - Rust：`CARGO_HOME=D:\Cache\cargo`（含 `cargo install` 工具与 crates.io 索引）、Limes 编译产物 `D:\Cache\limes\cargo-target`（通过本地 `.cargo/config.toml` 与 `scripts/verify.ps1` 生效）
  - Node / 前端：`PNPM_HOME=D:\Cache\pnpm\home`、`store-dir=D:\.pnpm-store`、`cache-dir=D:\Cache\pnpm\cache`、`npm_config_cache=D:\Cache\npm`
  - Android：`ANDROID_HOME=D:\Android\Sdk`、`ANDROID_NDK_HOME=D:\Android\Sdk\ndk\27.2.12479018`、`JAVA_HOME=D:\Android\jdk-17`、`GRADLE_USER_HOME=D:\Cache\gradle`、`ANDROID_USER_HOME=D:\Cache\android`
  - 离线 OCR / 运行测试数据：`ORT_CACHE_DIR=D:\Cache\limes\ort`、开发测试数据目录 `D:\LimesData`

## 5. 验收门禁（每次提交前必跑）

在宣告任何后端或核心模块任务完成前，必须执行并全部通过：
- Windows：`powershell -ExecutionPolicy Bypass -File scripts/verify.ps1`（若安装了 PowerShell 7+ 亦可使用 `pwsh -File scripts/verify.ps1`）
- Linux/macOS：`bash scripts/verify.sh`

门禁包含：
1. `cargo fmt --all -- --check`
2. `cargo clippy --workspace --all-targets -- -D warnings`
3. `cargo test --workspace`

涉及前端（`apps/desktop`）或安卓端（`apps/android`）时，额外通过对应子工程的类型检查与构建命令（`pnpm typecheck && pnpm build` / `./gradlew assembleDebug`）。
