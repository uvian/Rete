# 08. Rete（Limes）项目开发总览手册与手动发版指南

> **文档定位**：本文档汇总 **Rete**（仓库与底层代号 `Limes`）从构想到桌面端正式版落地的完整演进历程、当前进度、全仓工程结构、日常开发调试规范以及**手动打包、签名与内网 P2P 发版操作手册**，供项目维护者随时查阅与交接。
>
> **最后更新**：2026-12-19（基线 Commit `1bf2fc9`，桌面端版本 `v0.1.0`）

---

## 一、项目定位与核心技术基线

**Rete** 是一款面向企事业单位与设计院等**无外网 / 多网段隔离局域网办公环境**的去中心化 7×24 即时通讯与高速文件传输软件（替代飞秋 / 内网通）。

- **品牌与底层分离原则**：面向用户展示名称为 **`Rete`**（安装包 `Rete_x.y.z_x64-setup.exe`、窗口标题、托盘菜单、扫码网页抬头）；底层 Rust crate（`lm-*`）、协议魔数（`LM01`）、数据库文件名（`limes.db`）、配置文件（`limes.toml`）与 Tauri `identifier`（`com.limes.desktop`）保持稳定不变，确保跨版本数据与内网协议 100% 向前兼容。
- **核心架构红线（不可违背）**：
  1. **Headless Core + Thin UI 严格解耦**：全部网络发现、QUIC 传输、跃点中继、E2EE 加密、SQLite 持久化、断点续传与业务状态机封装于 `crates/*`；桌面端（`apps/desktop`）与移动端（`apps/android`）仅作薄壳 UI。
  2. **100% 纯离线**：聊天、文件/文件夹传输、离线 Emoji/表情包、离线 PP-OCRv4 识字、截图/贴图/长截屏、iOS 扫码互传、局域网 P2P 签名自更新均零公网依赖。
  3. **双宿主零落盘 E2EE 跃点穿透**：双网卡办公机自动充当 TTL=1 加密流式中继，内存令牌桶限流转发（默认 `40 MB/s`），绝不写盘、绝不可解密。
  4. **极低后台常驻内存**：关闭主窗口时主动销毁 WebView2 实例退至系统托盘（常驻内存约 `10–25 MB`），后台传大文件、收消息与中继转发不受影响。
  5. **防毁盘与防自锁**：大文件先写同卷 `<TargetPath>.part` + `BLAKE3` 校验原子重命名；收文件前强制校验目标盘保留 `512 MB` 安全余量；访问密码提供一次性 24 位恢复码。

---

## 二、项目演进历程与完整里程碑（33 个原子提交）

本项目严格执行「**先冻结契约 → 按 Session 分窗推进 → 每步必过验收门禁并独立 Commit → 四轮分区深度审计**」的工程纪律，两天内高密度高质量完成了整个核心引擎与 Windows 桌面端完全体：

| 阶段 | 时间 | 代表 Commit | 核心交付成果 |
| :--- | :--- | :--- | :--- |
| **Session 0 & 规划封板** | 2026-12-17 ~ 18 | `79078d3` `938292b` `3b14770` `a939646` | 审计修复前期规格 12 处隐患；固化用户体验与排版铁律；统一所有开发工具与构建缓存至 **D 盘**；初始化 Monorepo Workspace 与零警告验证门禁。 |
| **Session 1：协议与密码学** | 2026-12-18 | `8a76477` | `lm-proto`（Postcard 编解码、能力位、团队隔离 `network_hash`）+ `lm-crypto`（双层 Ed25519 身份与 `DeviceCert`、X25519+ChaCha20-Poly1305、Argon2id、BLAKE3）。 |
| **Session 2：持久化存储层** | 2026-12-18 | `7a8eb7d` | `lm-storage`（SQLite WAL + FTS5 中文 CJK 插空分词、CAS 去重 LRU、`.part` 断点续传、磁盘余量预检、日历日期索引、加密快照备份与幂等合并、数据目录搬家）。 |
| **Session 3：单网段网络层** | 2026-12-18 | `5b5344c` | `lm-net` Part 1（物理网卡过滤、多网卡 UDP `DiscoveryBeacon` 首包验签、QUIC mTLS + 千兆 BBR 调优、Stream `0x01`/`0x02`）+ `tools/cli-node`。 |
| **Session 4：双网卡跃点中继** | 2026-12-18 | `f45ea57` | `lm-net` Part 2（`BridgeGossip` TTL=1 分包、`RouteTable` 智能选路、Stream `0x03` 零落盘 `ThrottledStream` 令牌桶转发、流内 1-RTT E2EE、切网休眠自愈、3 节点自动化验证）。 |
| **Session 5：核心业务总控** | 2026-12-18 | `af2d815` | `lm-core`（串联全底层 crate，实现扫码配对、同账号增量同步、离线 Outbox、群聊补偿与群公告、批量群发、已读未读、15s 冷却震动、自动回复防循环、锁屏与恢复码）。 |
| **Session 6A & 6B：桌面端** | 2026-12-18 | `e7eea30` `3e014e9` `80c9067` `43c2bd7` | `apps/desktop`（Tauri v2 + React 19 + Tailwind CSS + Lucide + `@tanstack/react-virtual`）；关窗销毁 WebView2 托盘生命周期、全套聊天/传输/通讯录/设置中心、震动独立弹窗、锁屏、数据搬家与防火墙自检。 |
| **Fix-1 ~ Fix-5B：体验精修** | 2026-12-18 ~ 19 | `d4a2047` `0716c0c` `884af5e` `15c8ab8` `c38bb47` `f5a1255` | 深色标题栏同步、主题色/字体/聊天背景自定义、Telegram 风格右键与表情反应、引用预览修复、分层隐私通知、自定义头像同步、微信级一体化搜索与文件墙、**无损 Schema v2 自动备份升级**、工作台（剪贴板历史 / 常用短语 / 强回执 / 投票 / 去中心化可验真互动抓阄）。 |
| **Session 7A：OCR + iOS 互传** | 2026-12-19 | `345c197` `3a83960` | `lm-ocr`（纯离线 PP-OCRv4 `ort` CPU 推理、懒加载与 10 分钟空闲释放、缺失模型优雅降级）+ `axum` 局域网一次性 128-bit Token 二维码临时互传页；顺手根治窄屏虚拟列表滚动条震荡。 |
| **Fix-6：传输与表情打磨** | 2026-12-19 | `8dbd605` `37a41bd` | 传输中心搜索/删除/清空/跳转消息、修复 Win32 `SHOpenFolderAndSelectItems` 直达文件位置、引入离线无黑边 Emoji。 |
| **Session 7B & 7C：原生截图套件** | 2026-12-19 | `3515aa7` `7865f04` | 纯 Win32 API + `tiny-skia` 独立窗口线程（零 WebView2 占用）：多屏高 DPI 隐藏主窗截图、DWM 窗口吸附、5 种完整标注（矩形/箭头/马赛克/文字/序号 + 撤销栈）、桌面置顶贴图（`< 5MB`）、双格式一键复制（`CF_DIB`+`PNG`）、**纯 Rust 滚动长截屏拼接引擎**（吸顶固定栏剔除 + 梯度加权 NCC 匹配）。 |
| **V1.1-A & V1.1-B：内网运维增强** | 2026-12-19 | `618d2f9` `ed3531d` | 局域网 P2P Ed25519 签名自动更新 + 同账号多端个人资料（昵称/头像/签名）实时双向同步；局域网只读「临时共享柜」（严格防路径/符号链接越狱沙箱、ACL 与口令限频、复用 Stream `0x02`）。 |
| **Review-1 ~ Review-4：四轮深审** | 2026-12-19 | `1d6284b` `23b7d9c` `37c0cf5` `e873b62` | 分 4 个独立分区全面审计：堵死已吊销设备复活/非 ASCII 切片 Panic/7×24 缓存泄漏/锁屏浮窗残影/托盘退出 WAL checkpoint/Win32 GDI 句柄泄漏/OCR 失败不卸载/WebShare 滥用/前端 Portal 碰撞与全站零开发术语。 |
| **Brand Refresh：升级 Rete** | 2026-12-19 | `1bf2fc9` | 产品展示层全面焕新为 **`Rete`**，新增关于页 1969 ARPANET 书卷斜体致敬与 5 连击 `"LO"` 彩蛋，产出 `Rete_0.1.0_x64-setup.exe`。 |

---

## 三、当前进度全景与后续规划

### 已完成（桌面端达到可向全办公室发版状态）
- ✅ **核心引擎（`crates/lm-proto`, `lm-crypto`, `lm-storage`, `lm-net`, `lm-core`, `lm-ocr`）**：100% 完工并通过 4 轮安全与并发审计。
- ✅ **Windows 桌面端（`apps/desktop`）**：100% 完工并已产出 NSIS 安装包 `Rete_0.1.0_x64-setup.exe`（`13.16 MB`）。

### 待办 / 下一阶段规划
- 🔧 **发版前微调收尾（1 个轻量窗口）**：
  1. 修复原生截图 `overlay_win.rs` 中 `WM_LBUTTONUP` 提前调用 `ReleaseCapture()` 导致单击锁定识别窗口失效的同步重入 Bug；
  2. 升级「设置 → 快捷键」为真正的按键录制器（录制时挂起全局热键）并全局屏蔽 WebView2 浏览器默认热键（如 `Ctrl+P` 打印、`Ctrl+R`/`F5` 刷新、`Ctrl+S` 存网页）；
  3. 替换为用户设计稿的高清立体折带 `R` Logo 与 **100% 离线 Google Noto Color Emoji**；
  4. 替换发布者正式 Ed25519 公钥并重打发版安装包。
- 📱 **Session 8（原生 Android 客户端）**：完善 `crates/lm-ffi`（UniFFI）交叉编译 `.so`，开发 `apps/android`（Kotlin + Jetpack Compose + ForegroundService + `WifiManager.MulticastLock` + Share Sheet + 震动横幅通知 + 生物识别锁屏），实现手机 Wi-Fi 经双网卡电脑穿透纯有线台式机的全端闭环。
- 🗓️ **V1.1-C（远期 Backlog）**：基于 Session 7B 捕获底座的纯内网低延迟「看屏幕 + 画笔标注」轻量远程协助。

---

## 四、完整工程目录与模块职责

```text
D:\Anti\Limes\
├── AGENTS.md                           # 工程宪法（架构红线、视觉铁律、D 盘路径纪律、验收门禁）
├── Cargo.toml                          # Rust Workspace 根配置（排除 apps/desktop/src-tauri 加速核心验证）
├── .cargo/config.toml                  # 本机专用配置（已 .gitignore）：定向 target-dir 到 D 盘并精简 dev PDB
├── docs/                               # 冻结规格与演进手册（01~08）
│   ├── 01-architecture-outline.md
│   ├── 02-protocol-and-relay-spec.md
│   ├── 03-storage-and-schema.md
│   ├── 04-ui-and-productivity-spec.md
│   ├── 05-roadmap-and-milestones.md
│   ├── 06-environment-and-models.md
│   ├── 07-fix-phase-and-backlog.md
│   └── 08-developer-handbook-and-release-guide.md  # 本文档
├── scripts/
│   ├── verify.ps1                      # Windows 全仓验证门禁（fmt + clippy -D warnings + test）
│   └── verify.sh                       # Linux/macOS/CI 验证门禁
├── templates/                          # limes.toml 等配置模板
├── assets/
│   └── models/ocr/                     # 本地离线 PP-OCRv4 ONNX 模型目录（不入 Git）
├── crates/
│   ├── lm-proto/                       # 协议结构体、版本号、能力位、Postcard 编解码、更新/共享柜帧
│   ├── lm-crypto/                      # Ed25519 双层身份、DeviceCert、X25519/ChaCha20-Poly1305、Argon2id、更新验签
│   ├── lm-storage/                     # SQLite WAL+FTS5（CJK 分词）、v1→v2 无损迁移、CAS LRU、.part 断点、备份搬家
│   ├── lm-net/                         # 物理网卡枚举、UDP Beacon/Gossip(TTL=1)、QUIC mTLS(BBR)、零落盘限流中继
│   ├── lm-ocr/                         # 纯离线 PP-OCRv4 ONNX 引擎（ort CPU EP、懒加载与 10 分钟空闲卸载）
│   ├── lm-core/                        # 应用状态机总控（配对/同步/群聊/已读/震动/自动回复/抓阄/共享柜/更新/iOS WebShare）
│   └── lm-ffi/                         # UniFFI 导出骨架（供 Session 8 Android 调用）
├── tools/
│   └── cli-node/                       # 无头测试节点（支持 --simulate-subnet 3 节点跃点测试 + sign-release 发版签名）
└── apps/
    └── desktop/                        # Windows 桌面端（Tauri v2 + React 19 + TypeScript + Tailwind v4）
        ├── src/                        # 前端 Thin UI（ChatPane / SettingsPane / UnifiedSearchModal / workbench/* / ui/*）
        └── src-tauri/                  # Tauri Rust 宿主层（零业务逻辑）
            ├── tauri.conf.json         # 产品名 Rete、窗口与 NSIS 打包配置
            ├── icons/                  # 32x32 / 128x128 / icon.png / icon.ico
            └── src/
                ├── commands*.rs        # 薄 IPC 桥接命令（按功能拆分 commands / 6b / 7a / 7b / fix5 / share / update）
                ├── tray.rs             # 单实例唤醒、托盘菜单与 WebView2 销毁/重建生命周期
                ├── system_win.rs       # Windows 自启、全局热键、闲置检测、网络防火墙自检
                ├── notify.rs / nudge.rs# 分层隐私通知卡片与独立震动强提醒弹窗
                ├── clipboard.rs        # 后台剪贴板监听（与工作台历史联动）
                ├── errors.rs           # 统一友好中文错误脱敏层
                └── screenshot/         # 纯 Win32 + tiny-skia 原生截图/5 种标注/贴图/滚动长截屏独立线程套件
```

### 本机 D 盘工具与缓存路径规范（严禁占用 C 盘）
| 用途 | 路径 |
| :--- | :--- |
| Rust Cargo 缓存与 `cargo install` 工具 | `D:\Cache\cargo`（`CARGO_HOME`） |
| Limes/Rete 全部 Rust 编译产物 | `D:\Cache\limes\cargo-target`（`.cargo/config.toml` + `verify.ps1`） |
| ONNX Runtime 预编译缓存 | `D:\Cache\limes\ort`（`ORT_CACHE_DIR`） |
| 发版安装包归档目录 | `D:\Cache\limes\releases\` |
| pnpm / npm 缓存 | `D:\.pnpm-store`、`D:\Cache\pnpm\{home,cache,state}`、`D:\Cache\npm` |
| Android SDK / NDK / JDK / Gradle | `D:\Android\Sdk`、`D:\Android\Sdk\ndk\27.2.12479018`、`D:\Android\jdk-17`、`D:\Cache\gradle` |
| 运行期默认测试数据目录 | `D:\LimesData`（桌面指针位于 `%APPDATA%\Limes\bootstrap.toml`） |

---

## 五、日常开发、联调与验收门禁命令

### 1. 常规全量验收门禁（每次提交前必跑）
```powershell
# 1) Rust 核心工作区（fmt + clippy -D warnings + 全部单测/集成测试）
powershell -ExecutionPolicy Bypass -File d:\Anti\Limes\scripts\verify.ps1

# 2) 桌面前端 TypeScript 类型检查 + 生产构建
cd d:\Anti\Limes\apps\desktop
pnpm typecheck
pnpm build

# 3) Tauri 宿主层 Rust Clippy 与单元测试（不含 screenshot GUI 阻塞）
cargo clippy --manifest-path d:\Anti\Limes\apps\desktop\src-tauri\Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path d:\Anti\Limes\apps\desktop\src-tauri\Cargo.toml
```

### 2. 开发态实时热重载运行桌面端
```powershell
cd d:\Anti\Limes\apps\desktop
pnpm tauri dev
```

### 3. 本地双节点 / 3 节点跨网段中继命令行联调
```powershell
# 编译并查看 cli-node 全部联调参数（含 --simulate-subnet）
cargo run -p cli-node -- --help
```

### 4. 构建产物膨胀定期一键瘦身（如占用过大时）
```powershell
# 仅清编译中间产物，完整保留 D:\Cache\cargo\registry 与 D:\Cache\limes\ort 下载缓存
cmd /c "rmdir /s /q D:\Cache\limes\cargo-target"
New-Item -ItemType Directory -Path "D:\Cache\limes\cargo-target" -Force | Out-Null
```

---

## 六、完整手动发版与局域网 P2P 签名升级指南

### 步骤 1：发布者正式 Ed25519 签名密钥管理（已完成固化）

正式发布者 Ed25519 公钥已生成并固化于 [crates/lm-crypto/src/update.rs](file:///d:/Anti/Limes/crates/lm-crypto/src/update.rs#L19-L26)（`OFFICIAL_RELEASE_PUBLISHER_PK` / `OFFICIAL_RELEASE_PUBLISHER_PK_HEX`）：

- **正式私钥**：严格保存在仓库外部的 `D:\Secrets\rete-release-publisher.key`（64 位小写 hex，**严禁写入 Git 仓库、源码、文档或 Commit**），建议另行加密离线备份。
- **公钥备份**：`D:\Secrets\rete-release-publisher.pub`。
- （若仅在小范围测试环境临时切换信任公钥，可在测试机 `<DataDir>/limes.toml` 的 `[update]` 节配置 `trusted_publisher_pks = ["<64位hex公钥>"]` 覆盖内置公钥。）

### 步骤 2：升级版本号（每次发新版时同步改 3 处）
将版本号（如 `0.1.0` → `0.1.1`）同步更新于以下 3 个文件：
1. [Cargo.toml](file:///d:/Anti/Limes/Cargo.toml) → `[workspace.package].version`
2. [apps/desktop/package.json](file:///d:/Anti/Limes/apps/desktop/package.json) → `"version"`
3. [apps/desktop/src-tauri/tauri.conf.json](file:///d:/Anti/Limes/apps/desktop/src-tauri/tauri.conf.json) 与 [apps/desktop/src-tauri/Cargo.toml](file:///d:/Anti/Limes/apps/desktop/src-tauri/Cargo.toml) → `"version"`

### 步骤 3：跑通全部验收门禁并一键构建 Inno Setup 7 简体中文安装包
```powershell
# 1) 全仓检查（fmt + clippy -D warnings + test）
powershell -ExecutionPolicy Bypass -File d:\Anti\Limes\scripts\verify.ps1

# 2) 一键构建前端 → Tauri Release 可执行文件 → Inno Setup 7 现代简体中文安装向导
powershell -ExecutionPolicy Bypass -File d:\Anti\Limes\scripts\build-installer.ps1
```
脚本依次执行：
1. `apps/desktop` 下的 `pnpm build`（含 `tsc --noEmit` 类型检查与 `vite build`）；
2. `pnpm tauri build --no-bundle`（产出内置前端的 Release 可执行文件 `D:\Cache\limes\cargo-target\release\limes-desktop.exe`）；
3. 调用 `D:\Software\Inno Setup 7\ISCC.exe` 编译 [packaging/inno/Rete.iss](file:///d:/Anti/Limes/packaging/inno/Rete.iss)（`WizardStyle=modern dynamic` 原生 Win11 明暗自适应、内置简体中文语言包、`PrivilegesRequired=lowest` 非管理员友好安装、`CloseApplications=yes` 覆盖升级自动优雅关闭旧版且绝不触碰数据目录），使用 [packaging/inno/assets/](file:///d:/Anti/Limes/packaging/inno/assets/) 侧边图与图标；
4. 直接归档输出至：
   - `D:\Cache\limes\releases\Rete_<版本号>_x64-setup.exe`

> 如需在打包时**同步签发并校验** `.rete-release.json` 更新清单，可直接传入 `-SignKey` 参数（或在 GitHub 仓库 Secrets 中配置 `RETE_RELEASE_SIGNING_KEY`，推送 `v*` tag 后由 `.github/workflows/release.yml` 自动生成并随 GitHub Release 同步发布 `.rete-release.json`）：
> ```powershell
> powershell -ExecutionPolicy Bypass -File d:\Anti\Limes\scripts\build-installer.ps1 `
>   -SignKey "D:\Secrets\rete-release-publisher.key" `
>   -MinVersion "0.1.0" `
>   -Changelog "本次版本更新说明"
> ```

### 步骤 4：（可选）配置纯离线 OCR 模型包
离线 PP-OCRv4 模型（约 15–18 MB，不随 Git 提交）包含 4 个文件（详见 [06-environment-and-models.md](file:///d:/Anti/Limes/docs/06-environment-and-models.md)）：
- `ch_PP-OCRv4_det_infer.onnx`
- `ch_ppocr_mobile_v2.0_cls_infer.onnx`
- `ch_PP-OCRv4_rec_infer.onnx`
- `ppocr_keys_v1.txt`

将这 4 个文件放到程序安装目录旁的 `assets\models\ocr\`（或在客户端「设置 / `limes.toml`」的 `[ocr].model_dir` 指向内网共享/本地存放目录）即可启用纯离线截图与图片识字；缺失模型时客户端会自动优雅降级，不影响通讯与传文件。

### 步骤 5：为新版安装包生成 Ed25519 签名清单（用于内网 P2P 自动更新）
若未在步骤 3 中传入 `-SignKey`，可在打包完成后单独执行签名命令生成 `.rete-release.json` 清单：
```powershell
cargo run --release -p cli-node -- sign-release `
  --key "D:\Secrets\rete-release-publisher.key" `
  --file "D:\Cache\limes\releases\Rete_0.1.1_x64-setup.exe" `
  --version "0.1.1" `
  --min-version "0.1.0" `
  --platform "windows-x86_64" `
  --changelog "本次版本更新说明" `
  --require-official-key `
  --out "D:\Cache\limes\releases\Rete_0.1.1_x64-setup.rete-release.json"
```
命令会自动使用 `D:\Secrets\rete-release-publisher.key` 签名，并立即对清单与安装包执行一轮 Ed25519 签名 + 全文件 BLAKE3 闭环回环校验（同时客户端向后兼容旧版 `.limes-release.json` 清单）。

### 步骤 6：局域网内一键推送更新给全体同事
1. 在你自己的 **Rete** 桌面端进入 **「设置 → 关于与更新」**；
2. 点击导入刚才生成的 `Rete_0.1.1_x64-setup.exe` 与 `Rete_0.1.1_x64-setup.rete-release.json`（本地会自动验签与核对 BLAKE3 完整性，通过后开启局域网分享宣告）；
3. 局域网内（含跨网段跃点可达的）同事客户端会自动收到「发现新版本 v0.1.1」提示，点击 **「获取更新」** 即可 P2P 高速断点拉取，校验通过后点击 **「立即重启更新」**，程序会自动完成 SQLite WAL checkpoint 安全退出并拉起新安装包完成原地升级（保留全部聊天记录与设置）。

---

## 七、同事端首次部署与故障排查速查表

| 常见现场情况 | 快速定位与处理办法 |
| :--- | :--- |
| 同事打开软件看不到其他人 | 进入 **设置 → 网络与中继 → 网络与防火墙自检**：检查 Windows 当前网络是否被错设为「公用网络（Public）」（应改为「专用网络 Private」），并允许 Windows Defender 防火墙放行 Rete 的 UDP `47681` / `47682` 入站规则。 |
| 单位路由器开启 AP 隔离或跨三层 VLAN 禁广播 | 在通讯录点击 **「指定 IP 直连」** 或在 `limes.toml` 写入 1–2 台常开台式机的 `static_peers = ["192.168.x.x:47682"]` 即可互通并互相交换邻居表。 |
| 换电脑或数据盘迁移 | 在 **设置 → 账号与存储** 使用「一键迁移数据目录」或「导出加密备份（勾选包含本机身份）」→ 新电脑导入恢复即可无缝衔接全部聊天记录、通讯录与 CAS 媒体。 |
| 忘记客户端访问密码 | 在锁屏界面点击「使用恢复码重置」，输入首次设置密码时保存的 **24 位一次性恢复码** 即可重置锁屏且不丢失任何本地聊天记录。 |
| 数据库跨版本升级回滚 | 每次 Schema 升级（如 v1→v2）前系统会自动在 `<DataDir>` 生成 `limes.db.v{N}.bak` 完整快照；极端异常时停止 Rete、用该备份替换 `limes.db` 即可无损回滚。 |
