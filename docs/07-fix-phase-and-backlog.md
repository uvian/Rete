# 07. Session 6 → 7 Fix 阶段执行手册与 V1.1+ 演进追踪

本文档用于记录 **Session 6B 完成后、进入 Session 7A 之前** 的集中 UI 修复、体验精修与高频功能增强计划（**Session 6F：`Fix-1` ~ `Fix-5`**），以及 **V1.1+ 后续演进 Backlog**。

> **跨会话推进纪律（每开一个新对话窗口推进 1 个阶段）**
> 1. 每次仅推进表中 **1 个子阶段**，先核对本阶段的“涉及范围”与“防回归清单”，避免上下文膨胀或顺带引入显而易见的 UI Bug。
> 2. 完成后必须跑通对应验收门禁（`scripts/verify.ps1`、`pnpm typecheck && pnpm build`）并完成明暗双色 + 窄宽窗口 + DPI 视觉自检。
> 3. 阶段验收通过后，更新下方总览表的**状态与 Commit 记录**，再开启下一个对话窗口。

---

## 一、总览与推进记录

| 阶段 | 主题 | 涉及模块 | 数据库变更 | 当前状态 | 完成 Commit |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Fix-1** | 核心 UI 止血、主题深度自定义、聊天流体验与全站去 AI 味 | `apps/desktop`、`lm-storage` (`limes.toml`) | 无 | ✅ 已完成 | `fix(desktop): sync dark titlebar, fix narrow wrap/tooltips, add theme & wallpaper customization, and refine copy` |
| **Fix-2** | Telegram 风格右键交互、引用全链路修复与隐私分层通知 | `apps/desktop`、`lm-core` (`send_self_note`)、`lm-storage` (`limes.toml`) | 无 | ✅ 已完成 | `feat(desktop): add telegram-style context menus, fix reply previews end-to-end, and add privacy-aware notifications` |
| **Fix-3** | 自定义头像全链路、微信级一体化搜索与单会话文件墙 | `apps/desktop`、`lm-core`、`lm-storage` (查询) | 无 | ✅ 已完成 | `feat(desktop): enable custom avatar sync and unified wechat-style chat search & file wall` |
| **Fix-4** | Schema v2 无损升级地基、离线表情生态与 Telegram 表情评论 | `lm-storage` (`0002`)、`lm-proto`、`lm-core`、`apps/desktop` | **v1 → v2（自动备份+增量无损）** | ✅ 已完成 | `feat(core,desktop): add lossless schema v2 migration, offline emoji/stickers, telegram reactions, and invisible/dnd presence polish` |
| **Fix-5** | 重构「工作台」（剪贴板历史 / 常用短语 / 抓阄）与强回执/投票卡片 | `lm-storage`、`lm-proto`、`lm-core`、`apps/desktop` | 复用 v2 表与 `extra_json` | ✅ 已完成 | `feat(desktop,core): redesign workbench with clipboard history, quick phrases, and ack/poll cards` |
| **Fix-5B** | 群聊实时互动抓阄 / 盲盒抽签卡片（可复验公平性 & 离线同步补偿） | `lm-proto`、`lm-net`、`lm-core`、`apps/desktop` | 无（复用 v2 `messages.extra_json`） | ✅ 已完成 | `feat(desktop,core): add live interactive group raffle cards with verifiable fairness` |
| **Fix-6** | 全链路「直达文件所在位置」、传输中心检索/清理/消息溯源与离线无黑边 Emoji | `lm-storage`、`lm-core`、`apps/desktop` | 无 | ✅ 已完成 | `fix(desktop,storage): add transfer history search/cleanup, reliable file reveal, and clean offline emoji` |
| **V1.1-A** | 局域网 P2P Ed25519 签名自动更新 & 同账号多端资料实时双向同步 | `lm-proto`、`lm-crypto`、`lm-storage`、`lm-net`、`lm-core`、`tools/cli-node`、`apps/desktop` | 无 | ✅ 已完成 | `feat(core,desktop): add signed lan p2p auto-update and same-account profile live sync` |
| **V1.1-B** | 局域网“临时共享柜”（替代 Windows SMB 共享） | `lm-proto`、`lm-storage`、`lm-net`、`lm-core`、`apps/desktop` | 无（`limes.toml` 持久化，复用既有 `file_transfers`） | ✅ 已完成 | `feat(core,desktop): add read-only lan shared cabinet with sandbox, acl, passcode rate-limiting, and stream 0x02 pull` |
| **V1.1-C** | 纯内网低延迟“看屏幕 + 画笔标注”（依赖 Session 7B 捕获底座） | `lm-proto`、`lm-net`、`lm-core`、`apps/desktop` | 无 | 🗓️ Backlog | - |

---

## 二、铁律：防回归与视觉质量硬检查清单（每次修改必检）

以下均为已暴露的真实问题，**任何后续阶段修改 UI 时严禁再次引入**：

1. **窄窗口自适应（`minWidth: 420px`）**：
   - 所有消息气泡及内部 Flex 容器必须显式约束 `min-w-0 max-w-full`，文本必须使用 `whitespace-pre-wrap [overflow-wrap:anywhere]`，绝不允许长英文/URL/哈希串撑破气泡或被左侧裁切。
   - 窗口宽度变化时，虚拟列表（`@tanstack/react-virtual`）必须自动重新测量行高，避免气泡重叠或截断。
2. **浮层/Tooltip 零裁切**：
   - 所有 Tooltip、右键菜单、Popover 必须经由 `createPortal(..., document.body)` + 视口四向碰撞检测（Flip & Clamp）定位，绝不允许出现按钮提示或菜单被 `overflow-hidden` 容器切掉半个字的情况。
3. **明暗主题全链路一致**：
   - 任何新窗口（主窗口、托盘重建窗口、通知弹窗、震动提醒弹窗）均需同步 `window.set_theme(...)` 与 CSS `color-scheme`；严禁出现深色模式下原生标题栏、原生 `<select>` 下拉框或滚动条发白的问题。
4. **严禁“AI 宣传/开发术语”文案进入面向用户的界面**：
   - 界面中禁止出现「零云端依赖」「中继零落盘」「Argon2id」「Windows HKCU」「销毁 WebView2」「SQLite FTS5」「一键导出 .zip」「（绝不含xxx）」等开发者/宣传口吻。
   - 所有标签、说明、空状态均须采用克制、简短、自然的日常办公软件用语（参考微信/飞书/Telegram 桌面端）。
5. **数据库与配置绝对向后兼容**：
   - 冻结 `crates/lm-storage/migrations/0001_init.sql` 永不改动；严禁通过 `DROP TABLE` 重建 `messages` 主表；新结构迁移前自动生成 `limes.db.v{N}.bak`；`limes.toml` 新增字段一律带 `#[serde(default)]`。
6. **虚拟列表禁止“滚动条显隐 ↔ 宽度重测”抽搐死循环（`ChatPane.tsx` 实测教训）**：
   - **根因**：当 `overflow-y-auto` 容器上使用 `ResizeObserver` 监听内盒宽度 `contentRect.width`（或初始值混用 `clientWidth`），且回调内调用了 `virtualizer.measure()` 时：对于总高临界于视口高度的会话（典型如窄屏打开中等长度单聊），`virtualizer.measure()` 会瞬间清空已测行高缓存、退回较小的 `estimateSize`，导致总高跌破视口 → `6px` 垂直滚动条消失 → `contentRect.width` 变宽 `6px` → 再次触发 `ResizeObserver`；随后行高重测恢复溢出 → 滚动条重现 → 宽度缩窄 `6px` → 再度重置缓存，形成高频抖动与中间帧气泡重叠。
   - **强制规范**：
     1. 虚拟列表重测行高**严禁**调用会清空缓存的 `virtualizer.measure()`，必须仅对已挂载的 `[data-index]` 节点原地调用 `virtualizer.resizeItem(idx, Math.ceil(rect.height))`。
     2. `ResizeObserver` 判定宽度变化必须使用包含滚动条的外盒宽度（`entry.borderBoxSize?.[0]?.inlineSize ?? el.offsetWidth`，且初始值同取 `el.offsetWidth`），绝不能监听会随滚动条显隐跳变的 `contentRect.width` / `clientWidth`。
     3. 虚拟滚动容器统一添加 `[scrollbar-gutter:stable]`（保留滚动槽占位），彻底隔绝内容从短变长引发的横向微移与布局重排。

---

## 三、Session 6F 分阶段任务明细

### Fix-1：核心 UI 止血、主题深度自定义、聊天流体验与全站去 AI 味

- **目标**：一次性清零当前最影响日常观感的视觉缺陷，补齐个性化外观能力，清扫全站 AI 味文案，并预留可一键替换的品牌 Logo 位。
- **具体任务**：
  1. **深色模式原生标题栏同步**：
     - 在 Tauri 启动、主题切换（`update_app_settings`）及托盘重建窗口（`tray.rs::ensure_main_window`）三处统一同步 `window.set_theme(...)`（Windows 自动触发 `DWMWA_USE_IMMERSIVE_DARK_MODE`）。
     - 在 `index.css` 补全 `:root { color-scheme: light; }` 与 `.dark { color-scheme: dark; }`，修复原生 `<select>` 菜单发白问题。
  2. **主题深度自定义（持久化到 `limes.toml` 的 `[appearance]` 节，`#[serde(default)]`）**：
     - **自定义强调色**：内置办公克制色板（经典蓝、青岚绿、石墨灰、琥珀橙、黛紫、绯红）+ 自定义 HEX 取色器，自动派生 `--lm-brand`、`--lm-brand-hover`、`--lm-brand-soft` 与发件气泡底色。
     - **自定义字体**：支持切换系统默认及本机常见办公字体（微软雅黑、苹方/思源黑体、等宽混排等，支持手动输入本机字体名）。
     - **自定义字号**：支持全局/聊天区字号档位（紧凑 `12.5px` / 标准 `13.5px` / 舒适 `15px` / 大号 `16.5px`）实时生效。
     - **自定义聊天背景**：支持纯色/淡雅几何暗纹预设 + 上传本地图片（拷贝至 `<DataDir>/wallpapers/` 防失效），支持全局设置与**按单会话独立覆盖**，并提供背景透明度、模糊度与深色自动压暗遮罩调节，保障文字可读性。
  3. **窄屏布局与显眼 Bug 修复**：
     - 修复 `ChatPane.tsx` 气泡外层 Flex 缺 `max-w-full min-w-0` 导致的无换行与左侧裁切；补齐图片气泡与文件卡片的窄屏约束，并监听容器宽度变化触发虚拟列表重测。
     - 将 `Tooltip.tsx` 升级为 `createPortal` + 视口边缘自适应偏移，彻底解决图 1 左下角 `发送文件` Tooltip 被截断的问题。
     - 精简聊天顶栏冗余按钮（移除与底部输入栏重复的「发送文件」「发送文件夹」），窄屏下收缩水平内边距（`px-3 sm:px-5`），释放标题展示空间。
     - 修复 `ChatPane.tsx` 全局 `keydown` 监听缺少依赖数组的性能隐患。
     - 统一设置页左侧分类导航选中态样式（将突兀的通栏纯蓝条改为与全站一致的圆角柔和高亮）；修复 `Avatar` 在线绿点外圈底色在不同容器下的色差框。
  4. **聊天流可读性与滚动体验升级**：
     - 插入居中**日期分割线**（`今天`、`昨天`、`YYYY年MM月DD日`），合并 2 分钟内同人连发消息的重复头像与昵称。
     - 新消息到达时判断滚动位置：仅在接近底部时自动滚动，翻看历史记录时在右下角浮出 `↓ N 条新消息` 回底胶囊。
     - 聊天列表滚至顶部自动分页加载更早历史消息（突破 200 条上限）。
     - 支持拖拽输入区上边缘调整输入框高度。
  5. **全站去 AI 味文案清扫 & 统一 Logo 占位组件**：
     - 重写「关于 Limes」页面（移除“纯局域网离线运行（零云端依赖）”“端到端加密 · 中继零落盘”“汇总网卡…（绝不含聊天内容与密钥）”“一键导出 .zip”等 AI 宣传话术，改为简洁克制的版本、设备名、端口与“导出诊断日志”）。
     - 同步排查并润色设置页、工作台、空状态中的技术术语（如 `Argon2id`、`Windows HKCU`、`WebView2`、`SQLite FTS5`）。
     - 抽离 `<BrandLogo />` 独立组件（统一管理应用内 Logo 展示，方便后续定稿新图标后连同 `.ico`/托盘图标一并替换）。
- **验收标准**：
  - `scripts/verify.ps1`、`pnpm typecheck && pnpm build` 全绿。
  - 实测深浅色切换时标题栏与下拉框同步变色；窗口拖到最小宽度 `420px` 时长串英文正常换行无裁切；所有边缘按钮 Tooltip 完整显示；自定义强调色/字体/字号/聊天背景重启后持久保留；「关于」与设置页无 AI 味文案。
- **建议 Commit**：`fix(desktop): sync dark titlebar, fix narrow wrap/tooltips, add theme & wallpaper customization, and refine copy`

---

### Fix-2：Telegram 风格右键交互、引用全链路修复与隐私分层通知

- **目标**：彻底替换令人分心的悬浮操作条，修复文件传输助手与历史消息的引用缺陷，补齐可配置的隐私桌面消息通知系统。
- **具体任务**：
  1. **Telegram 风格 Portal 右键菜单（消息 + 会话列表统一）**：
     - 移除 `ChatPane.tsx` 消息旁的 `group-hover/msg:flex` 悬浮操作条，改为**右键单击消息**弹出菜单（阻止浏览器默认菜单；保留选中文字时的复制能力）。
     - 菜单经 `createPortal(..., document.body)` 渲染，应用**四向碰撞翻转 + 视口贴边留白（8px）算法**，突破聊天面板边界自由覆盖在窗口内最协调的位置。
     - 视觉样式：统一圆角卡片、柔和阴影、左图标（Lucide 16px）+ 右操作名（如「引用回复」「复制」「转发」「撤回」「重发」），分组间细分隔线，**「删除」采用红色图标与文字高亮**（同步为 Fix-4 预留顶部快捷表情胶囊挂载位）。
     - 同步将 `ConversationSidebar.tsx` 的 hover 按钮替换为右键菜单（置顶、免打扰、标为已读、删除会话）。
  2. **引用消息全链路彻底修复**：
     - 在 `lm-core` (`send_self_note`)、Tauri IPC (`commands.rs`) 与前端 (`App.tsx`) 全链路支持 `reply_to_id: Option<String>`，彻底解决在「我的设备（文件传输助手）」发送引用消息丢失的问题。
     - 在 `commands.rs::hydrate_messages` 中为带 `reply_to_id` 的消息直接从 SQLite 联查 `ReplyPreviewDto`（原发送者、消息类型、已格式化的摘要文本、图片缩略路径、撤回/删除状态），彻底解决引用超早历史消息无法显示原文以及文件夹 JSON 裸露问题。
     - 升级引用展示样式：支持文本、图片（左侧迷你缩略图）、文件/文件夹（左侧类型图标）的精致引用块，点击平滑定位并高亮原消息。
  3. **协调且注重隐私的桌面消息通知系统**：
     - 补齐 `events.rs` 中普通新消息（`CoreEvent::MessageReceived`）与大文件待确认（`FileOfferPending`）的通知派发（修复目前 `desktop_notify` 未生效、仅响铃无视觉提示的问题）；前台已聚焦且正停留在当前会话时不重复打扰。
     - 在 `limes.toml` `[notifications]` 增加 `notify_style` 选项（`#[serde(default)]`）：
       - **`popup`（默认）**：右下角弹出与当前主题（深浅色、强调色、字体）完全协调的成熟紧凑型通知卡片——**左侧发送者头像 + 右侧昵称/群名与小字时间 + 单行简略消息概述**（文本截断前若干字，图片/文件/表情简写为 `[图片]`、`[文件] xxx`、`[表情]`）；支持自动淡出、点击直达对应会话、短时间多条消息优雅合并防刷屏，并在开启「防窥屏：隐藏消息正文」或锁屏时自动脱敏为仅提示来源/新消息。
       - **`taskbar_only`（隐私推荐）**：不弹桌面浮窗，仅触发 Windows 任务栏闪烁（Win32 `FlashWindowEx`），窗口获得焦点自动停止。
       - **`tray_only`（极简隐私）**：不弹窗、不闪任务栏，仅在系统托盘图标周期性轻微闪烁提示未读，点击托盘或打开主窗自动停止。
       - **`silent`**：完全静默，仅保留应用内未读红点。
     - 保留独立的提示音开关，以及忙碌/勿扰状态下自动降级为仅闪烁或静默的保护机制。
- **验收标准**：
  - `scripts/verify.ps1`、`pnpm typecheck && pnpm build` 全绿。
  - 在「我的设备」、单聊、群聊中分别测试引用文本/图片/文件/超早历史消息均准确显示并可点击跳转；在主窗口四角边缘右键消息菜单不溢出不裁切；分别验证 4 种通知模式（含防窥屏与托盘关闭状态下的后台通知）正常触发且无内存泄漏。
- **建议 Commit**：`feat(desktop): add telegram-style context menus, fix reply previews end-to-end, and add privacy-aware notifications`

---

### Fix-3：自定义头像全链路、微信级一体化搜索与单会话文件墙

- **目标**：打通已具备后端基础的头像自定义与同步，重构割裂的搜索与媒体浏览体验为微信级一体化界面。
- **具体任务**：
  1. **自定义头像全链路打通**：
     - 前端新增头像选择与离线 `<canvas>` 正方形裁剪/压缩弹窗（输出 `256×256` PNG/WebP 控制广播体积），在 `NavRail` 个人名片与设置页「账号与存储」提供「更换头像 / 恢复默认」入口。
     - 补全 Tauri `update_profile` 接收 `avatar_bytes`（以及清除头像），并在 `SelfProfileDto` / `PeerDto` 暴露 `avatar_hash`，新增按 `avatar_hash` 读取 CAS 头像的命令。
     - 升级 `Avatar.tsx` 支持真实图片渲染、缓存与加载失败优雅降级为首字母；修复 `lm-core/src/handlers.rs` 收到同事头像落盘 CAS 时 `is_pinned = true` 防止被清理误删。
  2. **微信级一体化聊天搜索 + 单会话文件/图片墙**：
     - 将原有割裂的 `GlobalSearchModal` 与 `ChatDrawer` 融合重构：
       - 从聊天窗口顶部点击搜索默认进入「与 XXX 的聊天记录」（可一键切换「全部会话」），搜索框下方**无需输入关键词即可直接点击筛选**：`全部` | `文件` | `图片` | `日期`（全局模式下额外包含 `联系人` | `群聊`）。
       - **图片独立视图**：按月份分组的缩略图网格，支持文件名关键词过滤、点击大图预览、右键/悬浮按钮一键定位原消息。
       - **文件独立视图**：支持按类型（文档 / 表格 / 压缩包 / 全部）与发送者筛选，展示大小、发送者与日期，提供「打开」「定位本地文件夹」「跳转消息」。
       - **日期内嵌搜索**：点击「日期」在搜索面板内直接展示高亮活跃日期的紧凑月历，支持点选日期一键跳转上下文，或按日期范围联合检索关键词。
     - 在 `lm-storage` 补齐按媒体类型（图片/非图片文件）、发送者与时间范围筛选的查询接口。
     - 优化图片预览加载：按可见区域懒加载 + 后端缩略图缓存，替代一次性 200 条全量 Base64 读入内存的隐患。
- **验收标准**：
  - `scripts/verify.ps1`、`pnpm typecheck && pnpm build` 全绿。
  - 更换个人头像后本地即时刷新且局域网另一节点自动同步显示新头像；搜索弹窗空关键词可直接切换图片网格、文件列表与内嵌月历，输入关键词与日期筛选组合查询毫秒级返回。
- **建议 Commit**：`feat(desktop): enable custom avatar sync and unified wechat-style chat search & file wall`

---

### Fix-4：Schema v2 无损升级地基、离线表情生态与 Telegram 表情评论

- **目标**：建立面向长期演进的数据库零损升级护城河，完整交付离线表情库、自定义表情包及 Telegram 同款消息表情评论。
- **具体任务**：
  1. **Schema v2 无损升级机制（`lm-storage`）**：
     - 保持 `0001_init.sql` 冻结不动；升级引擎检测到旧版本时，先自动备份 `limes.db.v1.bak`（防极端断电/异常）。
     - 新增 `0002_social_and_workbench.sql`（全增量事务脚本，绝不重建 `messages` 表）：
       - `ALTER TABLE messages ADD COLUMN extra_json TEXT;`（安全承载贴图、投票、强回执等扩展元数据，完全兼容 `msg_type` 既有 `CHECK` 约束）。
       - `CREATE TABLE message_reactions (...)`（`(msg_id, user_id, emoji)` 联合主键 + `removed` 墓碑 + `updated_at`，支持多端同步去重）。
       - `CREATE TABLE custom_stickers (...)`（关联 pinned CAS 哈希、名称、宽/高、MIME、排序与添加时间）。
       - `CREATE TABLE clipboard_history (...)` 与 `CREATE TABLE quick_phrases (...)`（为 Fix-5 工作台一并落表，避免连续跳版本号）。
     - 升级 `backup.rs`：导入旧版 v1 `.limes-backup` 前自动对临时库执行 `run_migrations`，确保老备份无缝兼容导入新版，同时备份纳入新表。
     - 编写专项回归测试：构造真实 v1 测试数据库（含旧消息、FTS5 索引、传输记录），验证升级到 v2 后原消息条数、内容、全文搜索命中率 100% 无损。
  2. **离线 Emoji 库 + 自定义表情包**：
     - 聊天输入栏新增表情按钮，弹出双 Tab 面板（`Emoji` | `自定义表情`）：
       - `Emoji` 页：纯离线 Unicode 分类表情 + 中文检索；顶部显示「近期使用」区域，下方用**浅灰色细分隔线**自然隔开全部表情。
       - `自定义表情` 页：支持上传本地 PNG/JPG/WebP/GIF（存入 pinned CAS 防误删）、排序与删除管理；点击发送后在聊天气泡中以克制的无边框/轻边框贴图样式展示（最大 `140×140px`，支持 GIF 动图）。
     - 右键他人发来的自定义表情或普通图片，菜单提供 **「保存到表情库」** 一键收藏。
  3. **Telegram 风格消息表情评论（Reactions）**：
     - 协议扩展：`lm-proto` 在 `ControlFrame` **末尾追加** `MessageReaction` 变体并在 `ControlHello` 增加 `CAP_REACTIONS` 能力位（不向旧版节点误发新帧）；`SyncBatch` 支持同步表情反应。
     - 交互一：**鼠标悬浮消息时**，在气泡外侧右下角（自己消息在左下角）轻轻浮出一个极简圆点快捷反应按钮，点击/悬停展开常用表情快速评论（绝不挤压气泡排版）。
     - 交互二：**右键消息菜单顶部**挂载 Telegram 同款悬浮快捷表情胶囊条（6 个高频表情 + `⌄` 展开完整选择）。
     - 交互三：消息底部渲染 Telegram 同款圆润胶囊徽章（如 `👍 2`、`❤️ 1`），本人已点高亮主题色，再次点击取消，悬停胶囊显示点赞人名单。
- **验收标准**：
  - `scripts/verify.ps1`、`pnpm typecheck && pnpm build` 全绿，v1 → v2 无损迁移单测与旧备份合并单测全过。
  - 验证表情面板近期使用分隔线清晰、自定义 GIF/PNG 上传与右键收藏他人表情正常、两台局域网设备互评表情实时同步。
- **建议 Commit**：`feat(core,desktop): add lossless schema v2 migration, offline emoji/stickers, and telegram-style reactions`

---

### Fix-5：重构「工作台」为实用生产力中心（含抓阄小工具）& 轻量办公微协作卡片

- **目标**：彻底消除当前「工作台」左侧空心大白墙与全员“即将上线”的怪异感，落地本地剪贴板历史、常用短语库、随机抓阄小工具及群内强回执/接龙投票卡片。
- **具体任务**：
  1. **「工作台」布局与信息架构重构**：
     - 彻底移除原本空荡荡的 `w-60` 假侧栏与重复标题；改为**真正承载功能导航的左侧菜单**（`全部工具` / `剪贴板历史` / `常用短语` / `抓阄抽签`）+ 右侧清爽网格/工作区。
     - 整合已具备的办公工具入口（批量群发、指定 IP 直连、网络诊断）与新工具，对 Session 7 才交付的模块（截图/贴图/OCR/扫码互传）克制地折叠到次级区，不再喧宾夺主占满首屏。
  2. **本地剪贴板历史 + 常用短语库（纯离线 + SQLite FTS5 秒搜）**：
     - 轻量后台监听本机文本/图片剪贴板变化（去重、限容最近 100 条、支持手动暂停/一键清空/忽略敏感内容），接入本地 FTS5 毫秒检索，支持一键复制或直接插入当前聊天输入框。
     - **常用短语库**：支持按分类维护单位常用信息、固定路径、标准回复模板，在聊天输入栏与工作台均可一键调出插入。
  3. **实用小工具：「抓阄 / 随机抽签」（纯离线办公小工具）**：
     - 支持自定义候选名单/选项（支持换行批量粘贴，也支持**一键导入当前群成员或在线同事列表**）。
     - 支持三种办公高频模式：**随机抽取 N 人/项**（可选放回/不放回）、**随机排顺序**（如汇报/值班顺序）、**随机平均分组**；底层使用无偏安全随机算法（Fisher-Yates + `crypto.getRandomValues`）。
     - 保留近期抽签记录，支持**一键复制结果**或**直接转发到指定群聊/会话**（带参与项与时间摘要，公开透明可追溯）。
  4. **轻量办公微协作卡片（强回执通知 & 极简接龙/投票）**：
     - **带“收到”回执的通知卡片**：发消息时可切换「需要确认」模式，接收端点击卡片底部「已收到」按钮回传确认状态，发送方可一键查看已确认/未确认名单，告别群内“收到”刷屏。
     - **极简投票 / 接龙卡片**：支持在群聊中发起单选/多选投票或轻量接龙（如定会议时间、统计订餐、收集材料），基于 `extra_json` 与增量同步帧实现，零额外服务依赖。
- **验收标准**：
  - `scripts/verify.ps1`、`pnpm typecheck && pnpm build` 全绿。
  - 工作台页面视觉平衡、无大片死白、核心工具立即可用；剪贴板历史支持中英文秒搜且后台内存增幅可忽略；群聊实测强回执卡片与接龙投票双向同步准确。
- **建议 Commit**：`feat(desktop,core): redesign workbench with clipboard history, quick phrases, and ack/poll cards`

---

### Fix-5B：群聊实时互动抓阄 / 抽签卡片（可复验公平性 & 离线同步补偿）

- **目标**：在保留工作台「本地快速抓阄」的前提下，新增面向群聊的实时多人互动抽签卡片，无需修改数据库 Schema 版本，全群确定性收敛且可复验公平性。
- **具体任务**：
  1. **协议与离线补偿（`lm-proto`、`lm-net`、`lm-core`）**：
     - 复用 `messages.extra_json`（`kind: "raffle"`）承载抓阄卡片定义与状态，不改 SQLite Schema v2。
     - 在 `ControlFrame` 末尾追加 `RaffleAction(RaffleAction)` 并新增能力位 `CAP_INTERACTIVE_RAFFLE`（`1 << 6`），在 `SyncBatch` 末尾追加 `#[serde(default)] pub raffle_actions: Vec<RaffleAction>` 补齐离线成员增量同步补偿，保持完全向后兼容。
  2. **两种可复验群内实时互动模式**：
     - **报名联合开奖**（支持抽取 N 人 / 随机排序 / 平均分组，可选人数上限自动开奖或发起人手动开奖）：群成员点击「参与抽签」并各自贡献 32 字节随机凭据（首次报名锁定防刷重抽），开奖后全群按 `BLAKE3(msg_id || sorted(user_id || nonce))` + 无偏 Fisher-Yates 确定性洗牌，算出完全一致且可核验的结果。
     - **盲盒签筒**（即抽即看 / 抽完统一揭晓）：发起人设签池（2~64 签）并公布 `seed_commit = BLAKE3(host_seed)`（原始种子仅本地留存，绝不下发）；成员点击「抽一签」实时 1-RTT 无放回领取唯一签位，卡片实时显示已抽人员与剩余签数，抽完（或发起人提前揭晓）公布 `host_seed` 供全群校验承诺与签面一致性。
  3. **桌面端入口与防回归（`apps/desktop`）**：
     - 在群聊输入栏（与投票/确认通知并列）与工作台「抓阄抽签」均提供「发起群互动抓阄」入口；卡片视觉与 `CollabCards.tsx` 既有回执/投票卡片完全统一，提供展开式「核验凭证」抽屉，无技术/AI 术语，适配明暗主题与 `420px` 窄屏。
- **验收标准**：
  - `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1`、`pnpm typecheck && pnpm build`、`apps/desktop/src-tauri` `cargo clippy --all-targets -- -D warnings` 全绿，覆盖 `lm-proto` 编解码校验与 `lm-core` 端到端确定性、公平性及离线 `SyncBatch` 同步测试。
- **完成 Commit**：`feat(desktop,core): add live interactive group raffle cards with verifiable fairness`

---

### Fix-6：全链路「直达文件所在位置」、传输中心检索清理与离线无黑边 Emoji

- **目标**：修复 Windows 资源管理器定位含空格/中文路径时的失效问题，补齐聊天与传输中心全链路文件定位/历史管理/消息跳转，并用 100% 离线无黑边 Twemoji SVG 替代 Windows 粗黑边系统 Emoji。
- **具体任务**：
  1. **全链路「直达文件所在位置」**：
     - `apps/desktop/src-tauri/src/commands.rs` 重构 `reveal_in_explorer`：Windows 下优先调用 Win32 原生 `SHOpenFolderAndSelectItems`，并以 `raw_arg` 正确转义的 `explorer.exe /select,"..."` 作为兜底，规范化 `\\?\` / `\\?\UNC\` / 斜杠路径；当目标文件已被外部移动或删除时返回明确提示并支持一键打开尚存在的父目录。
     - `ChatPane.tsx` 与 `ImageLightbox.tsx` 补全普通文件、文件夹、图片（含粘贴发送与 CAS 图片、已发送但非 `done` 态本地文件、已接收文件）的路径解析，右键菜单与卡片底部稳定提供「打开文件」「在文件夹中显示」（图片同时提供「查看原图」）。
  2. **「传输中心」记录检索、管理与溯源**：
     - `lm-storage`、`lm-core` 与 `src-tauri` 补齐单条删除已结束记录与按范围批量清理（已完成 / 失败与取消 / 全部已结束）接口，自动跳过进行中任务且绝不删除本地磁盘文件。
     - `TransferCenterPane.tsx` 顶部新增紧凑实时搜索栏（支持文件名、相对路径、同事名）与「清理记录」Portal 下拉菜单（带二次确认弹窗），每条记录补齐单条删除、「定位文件」与「定位消息」（跳转至对应会话并高亮原消息）。
  3. **100% 离线无黑边 Emoji**：
     - 基于 `@twemoji/svg` 按需静态打包 `emojiData.ts` 与快捷反应覆盖的 184 个离线 SVG 资源（零公网 CDN URL），封装 `<EmojiGlyph />` 与 `<EmojiText />`，全面覆盖表情选择器、快捷反应条、消息底部反应胶囊、聊天气泡正文、引用摘要与会话列表预览，底层仍保留标准 Unicode 文本。
- **完成 Commit**：`fix(desktop,storage): add transfer history search/cleanup, reliable file reveal, and clean offline emoji`

---

## 四、Limes V1.1+ 后期功能演进 Backlog（Session 7 之后 / 按需插队）

严格遵守 **Headless Core + Thin UI**、**纯离线可用** 与 **低常驻内存（≤25MB）** 红线，按优先级与依赖关系排期如下：

### V1.1-A：局域网 P2P 签名自动更新 & 同账号多端资料实时双向同步（✅ 已完成）
- **定位**：解决断外网办公室内手动催同事升级的痛点，并补齐同账号多端个人资料（昵称、部门、头像、个性签名、离线提示语）确定性 LWW 实时双向热同步。
- **已落地实现**：
  - **密码学与签发工具**：`lm-proto` 定义 `ReleaseManifest`、`ReleaseManifestJson`、SemVer 比较、`CAP_SIGNED_UPDATE` / `CAP_UPDATE_SEEDER` 与 `ControlFrame` 尾部更新帧；`lm-crypto` 内置受信任发布者 Ed25519 公钥（支持 `limes.toml` `[update]` 配置覆盖）及签名 + 全文件 BLAKE3 验真；`tools/cli-node` 提供 `keygen-release` 与 `sign-release` 子命令生成 `.limes-release.json`。
  - **局域网 P2P 分发与安全交接**：发布者或已更新同事在设置页「关于与更新」导入安装包 + 签名清单并通过双重校验后自动向局域网广播；同事端发现新版后经 QUIC Stream `0x02`（支持跨网段 Stream `0x03` 跃点中继与 `.part` 断点续传，不污染聊天记录）拉取，下载完成二次验真后先执行 SQLite `PRAGMA wal_checkpoint(TRUNCATE)` 并有序关闭 `lm-core`，再安全拉起安装包并退出进程。
  - **同账号多端资料热同步**：`lm-core` 统一基于 `(profile_version, updated_at_ms)` LWW 合并并热更新内存 `local_profile`、`identity.key`、UDP `DiscoveryBeacon` 与 `SelfProfileUpdated` 事件；桌面端同步原子落盘 `limes.toml` `[profile]` 并即时刷新左上角头像与资料展示。
  - **验收 Commit**：`feat(core,desktop): add signed lan p2p auto-update and same-account profile live sync`。

### V1.1-B：局域网“临时共享柜”（替代 Windows SMB 共享）（✅ 已完成）
- **定位**：零系统权限配置、跨有线/Wi-Fi 网段可用的只读文件共享。
- **已落地实现**：
  - **只读共享协议与向后兼容**：`lm-proto` 在 `ControlFrame` 末尾追加 `ShareMetaRequest`/`ShareMetaResponse`、`ShareListRequest`/`ShareListResponse`、`ShareSearchRequest`/`ShareSearchResponse`、`SharePullRequest`/`SharePullResponse` 并新增 `CAP_SHARE_CABINET` / `CAP_SHARE_ACTIVE` 能力位，不向旧版节点误发新帧。
  - **绝对只读与防逃逸防护**：`lm-core/src/share.rs` 对远端相对路径严格拦截 `..`、盘符、绝对/UNC 路径、`:` 与非法字符，并以 `canonicalize()` 穿透符号链接与 Windows Junction 后强校验真实路径位于共享根目录内（列表、检索与统计同步过滤越界链接）。
  - **权限范围、口令限频与零迁移持久化**：共享柜配置通过 `#[serde(default)]` 持久化至 `limes.toml` `[share]`（不改 SQLite 表结构）；支持全体同事或指定群组/同事可见、可选加盐口令恒定时间校验（`ct_eq_hash`）及 5 次错误触发 60 秒限频冷却。
  - **高速传输与工作台界面**：文件拉取直接复用 Stream `0x02` 分片断点续传、512MB 磁盘余量预检、`.part` 原子落盘及双网卡 Stream `0x03` 跃点中继，统一纳入「传输中心」管理且不污染聊天会话；工作台新增「文件共享柜」（我的共享柜 / 发现共享柜、面包屑浏览、关键词检索、单文件及批量下载与本地定位）。

### V1.1-C：纯内网低延迟“看屏幕 + 画笔标注”（轻量远程协助）
- **前置依赖**：依赖 **Session 7B** 的 Win32 高性能屏幕捕获与 `tiny-skia` 原生透明窗口底座，排在 Session 7B 之后可最大化复用底层代码。
- **分阶段**：
  - 第一阶段：只读屏幕共享 + 双向实时画笔标注（千兆内网延迟 `< 30ms`）。
  - 第二阶段（可选）：受控端每次会话二次手动确认授权后，开启轻量键鼠接管，随时一键 ESC 立即收回控制权。

### 明确克制清单（坚持不做）
- ❌ 不做复杂审批流、考勤打卡、请假报销与组织架构权限树。
- ❌ 不做内置在线协同文档编辑器或重型内嵌浏览器。
- ❌ 不引入任何公网云端服务依赖或常驻高内存渲染进程。
