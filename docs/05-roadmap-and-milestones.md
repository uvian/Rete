# 05. 分阶段推进文档（Antigravity Session 执行手册）

为避免单次会话上下文膨胀导致编译抖动，本项目按 **Session 0 → Session 8** 推进。**每个 Session 均开启全新 Antigravity 对话**，仅处理 1–2 个 crate 或独立模块，完成后跑通验收门禁并提交一次 `git commit`。

---

## Session 0：仓库初始化与静态契约落地
- **目标**：初始化 Git 仓库、Rust Workspace 骨架、CI/本地验证脚本，固化文档。
- **涉及目录**：根 `Cargo.toml`、`crates/*` 空包占位、`scripts/verify.ps1`、`scripts/verify.sh`、`.gitignore`。
- **验收标准**：`cargo check --workspace` 零警告通过。
- **Commit**：`chore: init limes workspace and verification gates`

## Session 1：协议与密码学地基（`lm-proto` + `lm-crypto`）
- **目标**：实现全部协议结构体（Postcard 编解码、版本号、能力位、`app_version`、`network_hash` 团队暗号隔离、`PresenceStatus`/个性签名、`ReadReceipt`、`NudgeFrame`、`GroupAnnouncement`、`FileReject`、`ProfileSync`、`AutoReply` 标记）、双层身份密钥（Ed25519 `UserID`/`DeviceID` + `DeviceCert` 签发与验签）、X25519+ChaCha20-Poly1305 会话加密、`Argon2id` 访问密码/恢复码与备份口令派生、BLAKE3 流式分片哈希。
- **涉及 crate**：`crates/lm-proto`、`crates/lm-crypto`。
- **验收标准**：单元测试覆盖正常编解码、伪造签名拦截、E2EE 加解密一致性、`Argon2id` 口令与恢复码校验、10MB 虚拟文件分片哈希校验；`verify` 脚本全绿。
- **Commit**：`feat(core): implement lm-proto wire format and lm-crypto dual-tier identity`

## Session 2：本地持久化层（`lm-storage`）
- **目标**：实现 SQLite（WAL + FTS5 CJK 插空分词）连接池、自动 Migration 引擎、联系人（含个性签名/离线提示语/拉黑屏蔽）/设备/会话/群组（含置顶群公告）/消息/已读回执表/草稿/Outbox CRUD、全文搜索与**按日历日期查询及跳转接口**、CAS 小媒体读写去重与 LRU 淘汰、`.part` 同卷原子落盘 + 磁盘剩余空间预检 + `chunk_bitmap` + 路径安全清洗、以及**数据目录迁移 / 聊天记录快照备份导出与幂等合并 / 存储统计清理**核心接口。
- **涉及 crate**：`crates/lm-storage`。
- **验收标准**：使用临时目录跑通集成测试——写入 1000 条中英文消息毫秒级 FTS5 检索（验证 1/2/多字中文命中）与日历日期列表/跳转查询、群聊已读回执写入与已读/未读名单查询、模拟传输中断 50% 后重启并续传完成原子重命名、CAS 重复写入同一图片仅生成 1 份文件、验证加密备份导出与跨库幂等合并无数据丢失。
- **Commit**：`feat(storage): implement sqlite wal/fts5, cas cache, resumable parts, and backup/migration`

## Session 3：单网段发现、QUIC 传输与无头测试节点（`lm-net` Part 1 + `cli-node`）
- **目标**：实现物理网卡枚举与虚拟网卡过滤、UDP `DiscoveryBeacon` 广播/监听、QUIC (`quinn`) 服务端/客户端、Stream `0x01` 文字收发与 Stream `0x02` 大文件分片断点续传。
- **涉及 crate**：`crates/lm-net`、`tools/cli-node`。
- **验收标准**：在本地或两台局域网机器启动两个 `cli-node`，自动互相发现、互发文字消息、传输 500MB+ 测试文件并在中途 `Ctrl+C` 杀进程后重启成功续传且 BLAKE3 一致。
- **Commit**：`feat(net): add multi-nic discovery, quic transport, and cli-node`

## Session 4：多网卡跃点穿透与 E2EE 零落盘中继（`lm-net` Part 2）
- **目标**：实现 `BridgeGossip`（TTL=1）、`RouteTable` 智能选路（直连优先/空闲桥接切换）、QUIC Stream `0x03` 零落盘 `copy_bidirectional` 转发、令牌桶限流与中继流内 E2EE 封装；补齐休眠/切网自愈监听。
- **涉及 crate**：`crates/lm-net`、`tools/cli-node`（新增 `--simulate-subnet` 参数方便单机 3 节点自动化测试）。
- **验收标准**：单机或实机 3 节点（A 仅网段1、B 双网段桥接、C 仅网段2）集成测试通过：A 自动发现 C、A 经 B 向 C 发送加密文字与大文件、验证 B 磁盘零写入且抓包看不到明文、验证 B 限流生效。
- **Commit**：`feat(net): implement dual-homed ttl-1 gossip and zero-disk e2ee relay`

## Session 5：业务状态机总控与同账号/群聊同步（`lm-core`）
- **目标**：串联 `lm-crypto`、`lm-storage`、`lm-net`，对外提供统一异步 API 与事件流（`CoreEvent`）；实现异设备二维码扫码配对、同账号增量同步、去中心化群聊离线补偿与群公告、免建群批量群发消息/文件、文件夹流式发送队列（含磁盘余量预检与桌面大文件接收确认阈值）、**单聊/群聊已读回执统计、震动呼唤（`Nudge`）派发与 15s 冷却限频、团队暗号隔离与本地拉黑过滤、在线状态/个性签名/离线提示语预同步、离开自动回复（防循环冷却）与本地访问密码/恢复码锁屏校验**。
- **涉及 crate**：`crates/lm-core`。
- **验收标准**：`cli-node` 升级接入 `lm-core`，通过端到端测试验证“同一账号两台设备配对后同步历史消息”“离线群友上线自动补齐消息”“单聊/群聊已读回执”“震动呼唤频控”“离开自动回复防循环”“团队暗号隔离与拉黑拒收”及“磁盘余量不足安全拒收”。
- **Commit**：`feat(core): wire lm-core state machine, multi-device sync, group catch-up, presence, and nudge`

## Session 6：Windows 桌面端上线（`apps/desktop` Tauri v2 + React）
- **目标**：搭建 Tauri v2 + React 19 + TypeScript + Vite + Tailwind CSS + Lucide + `@tanstack/react-virtual` 现代办公界面（严格遵守 `AGENTS.md` 用户体验与 4/8px 网格布局铁律；包含明暗双色、虚拟滚动聊天列表、单聊/群聊已读未读与已读名单、自定义文案震动弹窗呼唤、在线状态切换/自动离开/个性签名/自定义离线提示与自动回复、客户端访问密码锁屏+一次性恢复码与闲置自动锁屏、免建群批量群发与置顶群公告、引用/撤回/转发/草稿/图片大图查看器/资源管理器定位、拖放防误拖确认与大文件接收/另存为/拒收、左侧底部极简网络与中继状态胶囊、传输中心、全局搜索定位与**日历日期跳转**、通讯录直连/跃点/团队暗号/拉黑与手动 IP 兜底、扫码配对与设备吊销、数据目录搬家/接收路径修改/聊天记录备份恢复、开机自启与网络自检），实现托盘最小化销毁 WebView2 与单实例锁。
- **涉及目录**：`apps/desktop`。
- **验收标准**：打包出 Windows 安装包，主窗口关闭后托盘常驻内存 ≤ 25MB，锁屏与后台传大文件/中继节点均不受影响；完成明暗双色与多 DPI 视觉排版自检无错位截断；两台 Windows 电脑完成全流程实测（含自定义震动弹窗、已读回执、群发/群公告、日历跳转与密码锁屏恢复码）。
- **Commit**：`feat(desktop): build tauri v2 react office ui with tray teardown, nudge, app lock, and data migration`

## Session 6F（Fix 阶段）：桌面端 UI 深度精修、交互重构与高频功能补强（`Fix-1` ~ `Fix-5`）
- **定位**：插在 Session 6B 与 Session 7A 之间的专项打磨阶段，彻底清零已审查出的桌面端 UI/交互缺陷，重构「工作台」、去 AI 味文案、升级主题与隐私通知，并完成数据库 v1 → v2 无损演进。
- **分阶段追踪文档**：详见 [`docs/07-fix-phase-and-backlog.md`](./07-fix-phase-and-backlog.md)（共拆分为 5 个独立新窗口可逐次推进的子阶段）：
  - **Fix-1**：深色模式原生标题栏同步、主题深度自定义（强调色/字体/字号/聊天背景）、窄屏换行与 Tooltip 裁切修复、聊天流日期分割与分页加载、全站去 AI 味文案清扫与 `<BrandLogo />` 占位。
  - **Fix-2**：Telegram 风格 Portal 右键菜单（消息+会话）、引用消息全链路修复（含 `self` 会话与多媒体/历史预览）、隐私分层桌面通知（头像+昵称+简略概述右下角卡片 / 仅任务栏闪烁 / 仅托盘闪烁 / 静默）。
  - **Fix-3**：自定义头像全链路同步、微信级一体化聊天搜索（空词直达 `文件 / 图片 / 日期`）与单会话文件墙。
  - **Fix-4**：Schema v2 自动备份无损升级（零损兼容老消息库与旧备份）、离线 Emoji 库（顶部近期使用浅灰分隔）+ 自定义表情上传/收藏、Telegram 风格消息表情评论（含悬浮右下角快捷反应）。
  - **Fix-5**：彻底重构「工作台」（消除空心死白侧栏）、本地剪贴板历史（FTS5 秒搜）+ 常用短语库 + **抓阄抽签小工具**、群聊/单聊强回执“收到”通知卡片与极简接龙投票卡片。
- **验收标准**：每个子阶段均独立跑通 `scripts/verify.ps1` + `pnpm typecheck && pnpm build` + 明暗双色/窄宽窗口/DPI 视觉自检，并在 `docs/07-fix-phase-and-backlog.md` 登记完成状态与 Commit。

## Session 7A：离线 OCR 引擎与 iOS 临时网页互传（`lm-ocr` + 临时 Web 服务）
- **目标**：实现 `lm-ocr`（基于 `ort` + `ndarray` + `imageproc` 加载本地 PP-OCRv4 ONNX 模型，完成 DBNet 检测后处理、方向分类、CTC 识别解码、懒加载与 10 分钟空闲释放、缺失模型优雅降级），并在桌面端/独立模块中实现按需启停、带 128-bit Token 与自动过期的局域网 `axum` 二维码临时互传页（供 iPhone 扫码）。
- **涉及目录**：`crates/lm-ocr`、`apps/desktop`（仅接入图片右键 OCR 命令与扫码互传弹窗）。
- **验收标准**：断网状态下对中英文截图与文档图片跑通 `lm-ocr` 单元测试与空闲内存释放测试；iPhone 扫码浏览器可与电脑双向传文件且过期/无 Token 访问被拒。
- **Commit**：`feat(productivity): add offline pp-ocrv4 engine and ios lan web share`

## Session 7B：Windows 原生超级截图、完整标注、贴图与一键复制（`apps/desktop`）
- **目标**：基于纯 Win32 API（`windows` crate）+ `tiny-skia` 在独立窗口线程中实现零 WebView2 占用的多显示器 DPI 感知截图与贴图套件：
  - 全局热键隐藏主窗截图 + DWM 窗口智能吸附 + 放大镜；
  - 完整标注工具组（矩形、箭头、马赛克、DirectWrite/GDI 清晰中文文字、自动递增序号标记 + 撤销/重做栈）；
  - **桌面贴图（Pin to Screen）**（置顶拖拽、滚轮缩放、半透明调节、右键菜单）与 **一键复制**（同步写 `CF_DIB` + `PNG` 系统剪贴板）及一键调用 `lm-ocr`。
- **涉及目录**：`apps/desktop/src-tauri`（原生窗口与标注子模块）。
- **验收标准**：多显示器混用缩放比环境下隐藏主窗截图与窗口吸附准确；5 种标注（含中文文字与序号）清晰美观且悬浮工具栏严格符合排版铁律；贴图置顶单张内存 `< 5MB` 不增 WebView 进程；一键复制可在微信/WPS/Limes 直接粘贴且 `lm-ocr` 联动识别准确。
- **Commit**：`feat(desktop): add native win32 screenshot, full annotations, pin-to-screen, and one-click copy`

## Session 7C：滚动长截屏拼接引擎与交互闭环（`apps/desktop`）
- **目标**：在原生截图套件中新增纯 Rust 滚动长截屏引擎与侧边实时预览控制条：支持自动滚轮（`SendInput`）与手动滚轮双模式、帧间静态像素掩码剔除吸顶/吸底固定导航栏、底部条带 NCC 梯度加权模板匹配精准位移拼接、滚到底自动收尾与随时手动“完成”，拼接成品无缝衔接到标注、贴图、OCR 与一键复制。
- **涉及目录**：`apps/desktop/src-tauri`（`scrolling_capture` 独立子模块，附合成帧单元测试）。
- **验收标准**：单元测试覆盖带 Sticky Header 合成长图精准无重影拼接；实机对长网页、Word/PDF 文档与聊天记录滚动长截屏拼接自然、无重复导航条、支持直接贴图与一键复制。
- **Commit**：`feat(desktop): add scrolling screenshot engine with sticky-header removal and ncc stitching`

## Session 8：原生 Android 客户端与全端联调（`lm-ffi` + `apps/android`）
- **目标**：使用 `UniFFI` 导出 `lm-core` 接口并交叉编译 Android `.so`；使用 Kotlin + Jetpack Compose 实现 4 个核心页面（消息、通讯录、传输、我的/扫码配对）、Share Sheet 分享接入、ForegroundService 常驻保活、大文件元数据卡片按需拉取、跨端剪贴板、**高优先级震动呼唤横幅通知（含自定义文案与手机振动）、单聊/群聊已读未读状态、在线状态/个性签名展示以及访问密码 + 指纹/人脸生物识别解锁（`BiometricPrompt`）**。
- **涉及目录**：`crates/lm-ffi`、`apps/android`。
- **验收标准**：安卓手机连办公室 Wi-Fi，通过双网卡电脑跃点穿透，与纯有线台式机实现扫码同账号绑定、聊天同步、自定义震动呼唤互弹、已读回执互通与微信/相册直接分享文件到台式机。
- **Commit**：`feat(android): add uniffi bindings and native jetpack compose client`

---

## V1.1+ 后期功能演进 Backlog（详见 `docs/07-fix-phase-and-backlog.md`）
- **V1.1-A（最高优先级）**：局域网 P2P Ed25519 签名自动更新（断外网办公室 30 秒无缝升级）。
- **V1.1-B**：局域网“临时共享柜”（只读目录共享、访问密码/群组可见、复用 QUIC 断点续传与双网卡跃点）。
- **V1.1-C（依赖 Session 7B 捕获底座）**：纯内网低延迟“看屏幕 + 画笔标注”（第一阶段只读共享+画笔，第二阶段可选二次确认轻量键鼠协助）。
- **明确不做**：复杂审批流、考勤打卡、组织架构权限树、在线协同文档编辑与重型内嵌浏览器。
