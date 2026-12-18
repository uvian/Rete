# 03. 数据存储架构与 SQLite Schema 规范

本文件为 `lm-storage` 的冻结契约。设计目标是**元数据集中索引、小媒体自动去重、大文件人类可读且永不损坏、数据目录支持一键迁移**。

## 1. 数据目录布局

首次启动引导用户选择非系统盘（如 `D:\LimesData`）作为根数据目录，桌面端在 `%APPDATA%\Limes\bootstrap.toml` 中仅保存指向 `<DataDir>` 的路径指针（一键迁移数据目录只需修改该路径并搬移目录即可；移动端默认使用 App 私有存储 + 系统 Download 归档）：

```text
<DataDir>/
├── limes.toml              # 本机运行时与模型配置
├── limes.db                # SQLite 主数据库（WAL 模式 + FTS5 全文索引）
├── limes.db-wal / -shm     # SQLite WAL 伴随文件
├── identity.key            # 本地加密保护的私钥与设备证书（Windows 用 DPAPI 加密，Android 用 Keystore 保护，CLI/测试用 0600 权限）
├── cas/                    # 内容寻址缓存（图片/截图/语音等 <20MB 媒体）
│   └── ab/                 # 按 BLAKE3 前两位分桶，避免单目录文件过多
│       └── ab12cd34...bin
├── RecvFiles/              # 用户接收的正式文件与文件夹（人类可读归档；接收中同目录写 <TargetPath>.part）
│   └── 2026-12/
│       └── 张三/
│           ├── 控规总图_v3.dwg
│           └── 控规总图_v3 (1).dwg
└── logs/                   # 按日轮转结构化日志（最多保留 7 份，单份 <=10MB）
```

## 2. 分流存储、路径安全与防损坏策略

1. **小媒体（图片、截图、语音、头像）→ CAS 缓存**：
   - 以 `BLAKE3` 哈希命名存入 `cas/<h[0..2]>/<hash>`，同一张图发给 20 位同事仅占一份空间。
   - 配套 `cas_objects` 元数据表记录大小、收藏状态与最近访问时间（不依赖 Windows 默认关闭的 NTFS `atime`），支持配置缓存上限（默认 2GB）与保留天数（默认 90 天），超限时按 LRU 清理未收藏缓存。
2. **正式文件与文件夹 → 可读归档目录（同卷原子落盘）**：
   - 默认路径：`<DataDir>/RecvFiles/<YYYY-MM>/<SenderName>/<OriginalName>`，重名自动追加 ` (1)`、` (2)`，不覆盖已有文件。
   - **严格路径清洗红线**：接收方对来自网络的 `SenderName`、`file_name` 与 `rel_path` 必须执行强制安全清洗：拒绝或剥离 `..`、绝对路径、盘符前缀、NTFS 备用数据流（`:`）、非法字符与 Windows 保留设备名（`CON`/`PRN`/`AUX`/`NUL`/`COM1-9`/`LPT1-9`）及尾部空格/句点，并校验规范化后的最终路径严格位于 `RecvFiles` 根目录之内。
   - 接收时**一律在最终目标同目录写入 `<TargetPath>.part`**（保证同卷零拷贝原子重命名，避免跨盘移动大文件），已校验分片位图持久化至 SQLite `file_transfers.chunk_bitmap`。
   - 全部分片接收并通过分片 `blake3_chunk` 校验后，执行一次异步流式全文件 `BLAKE3` 校验（核对 `FileOffer.blake3_file_hash`），通过后再执行原子重命名 `rename(".part", final_path)`，确保用户文件夹内永远不会出现半成品或损坏文件。
3. **秒传与断点续传**：
   - 发送前在后台线程按 1MB 分片流式计算全文件 `blake3_file_hash`（不阻塞 UI）；接收方收到 `FileOffer` 后先查本地 `file_transfers` 是否已有同哈希 `state='done'` 记录，**且必须二次验证该本地文件当前仍存在于磁盘且字节长度匹配**，命中则直接本地复制/归档完成秒传（若已被用户删改则回退正常传输）；未命中再查是否有同哈希未完成的 `.part` 任务（续传并返回 `chunk_bitmap`）。
4. **双端大文件保护与磁盘余量安全红线**：
   - **目标盘剩余空间强制预检**：接收任何文件或文件夹前，必须检查目标归档盘可用空间；若 `free_bytes < total_size + disk_free_reserve_mb (默认 512MB)`，立即拒绝接收并向用户明确告警，严禁把磁盘写爆导致 SQLite WAL 损坏。
   - **桌面端接收确认阈值**：桌面端收到 `<= desktop_auto_accept_max_mb`（默认 `200MB`，可在设置调整或切换“全部自动接收”）的常规文件时自动静默落盘；超过阈值的大文件或大文件夹先入库 `file_transfers (state='pending_manual')`，由用户选择 `[接收]` / `[另存为...]` / `[拒收]`。
   - **移动端大文件保护**：Android 端收到 `> 20MB`（可配置）的文件消息时，仅入库 `messages` 与 `file_transfers (state='pending_manual')`，不自动落盘本体；用户点击“接收/从电脑拉取”时才启动流式下载。

## 3. SQLite 初始化参数与全文检索分词规范

每次连接必设：

```sql
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA temp_store = MEMORY;
```

> **并发模型**：`lm-storage` 使用单写连接（串行化写事务消除 `SQLITE_BUSY`）+ 只读连接池（`r2d2_sqlite`），并通过 `tokio::task::spawn_blocking` 封装，绝不阻塞异步网络调度线程。

### 中文 FTS5 全文检索方案（解决 `unicode61` 不分词痛点）
SQLite 原生 `unicode61` 分词器仅按空格与标点切分，无法直接检索连续中文子串（例如在 `"控规评审会"` 中搜 `"控规"` 会返回空）。为此冻结以下**零外部依赖、亚毫秒级**索引与查询策略：
- **写入索引前预处理**：`lm-storage` 在写入 `messages_fts.searchable_text` 时，将所有 CJK 统一表意字符按单字以空格分隔（例如 `"明天开控规总图_v3.dwg评审会"` 转换为 `"明 天 开 控 规 总 图 v3 dwg 评 审 会"`），英文单词与数字保持完整。
- **查询时预处理**：用户输入关键词按相同规则对 CJK 字符插空后构造 FTS5 短语查询（如搜 `"控规"` 转为 `'"控 规"'`，搜 `"控规 v3"` 转为 `'"控 规" v3*'`）。
- **效果**：原生支持 1 字、2 字及任意长度中文精确子串匹配、英文前缀匹配与文件名检索，索引体积小且无需第三方 C 分词动态库。

## 4. 完整初始 Schema（`migrations/0001_init.sql`）

```sql
-- 0. Schema 迁移版本记录表（由 Migration Runner 维护）
CREATE TABLE IF NOT EXISTS schema_migrations (
    version       INTEGER PRIMARY KEY,
    applied_at    INTEGER NOT NULL
);

-- 1. 联系人（按 UserID 聚合，异设备同账号只显示一条）
CREATE TABLE IF NOT EXISTS peers (
    user_id         TEXT PRIMARY KEY,
    display_name    TEXT NOT NULL,
    department      TEXT NOT NULL DEFAULT '',
    avatar_hash     TEXT,
    remark          TEXT NOT NULL DEFAULT '',
    status_text     TEXT NOT NULL DEFAULT '',    -- 个性签名
    offline_notice  TEXT NOT NULL DEFAULT '',    -- 预同步缓存的自定义离线提示语（对方关机时本地展示）
    profile_version INTEGER NOT NULL DEFAULT 0,
    is_blocked      INTEGER NOT NULL DEFAULT 0,  -- 本地拉黑/屏蔽标记（1 表示静默拒收其消息/文件/震动）
    is_self         INTEGER NOT NULL DEFAULT 0,
    updated_at      INTEGER NOT NULL
);

-- 2. 设备表（归属于某个 UserID）
CREATE TABLE IF NOT EXISTS devices (
    device_id     TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES peers(user_id) ON DELETE CASCADE,
    device_name   TEXT NOT NULL,
    device_type   TEXT NOT NULL CHECK (device_type IN ('desktop', 'android')),
    pub_key       BLOB NOT NULL,
    dh_pub_key    BLOB NOT NULL,
    cert_sig      BLOB NOT NULL,
    issued_at     INTEGER NOT NULL DEFAULT 0,
    is_revoked    INTEGER NOT NULL DEFAULT 0,
    last_seen_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_devices_user ON devices(user_id);

-- 3. 会话表（单聊 conv_id = 'dm:' || user_id；群聊 conv_id = 'grp:' || group_id；自己为 'self'）
CREATE TABLE IF NOT EXISTS conversations (
    conv_id       TEXT PRIMARY KEY,
    conv_type     TEXT NOT NULL CHECK (conv_type IN ('self', 'dm', 'group')),
    title         TEXT NOT NULL,
    is_pinned     INTEGER NOT NULL DEFAULT 0,
    is_muted      INTEGER NOT NULL DEFAULT 0,
    unread_count  INTEGER NOT NULL DEFAULT 0,
    last_msg_id   TEXT,
    last_msg_at   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_conv_order ON conversations(is_pinned DESC, last_msg_at DESC);

-- 4. 群组元数据与成员表（支撑去中心化群聊版本同步与置顶群公告）
CREATE TABLE IF NOT EXISTS groups (
    group_id        TEXT PRIMARY KEY,
    conv_id         TEXT NOT NULL UNIQUE REFERENCES conversations(conv_id) ON DELETE CASCADE,
    owner_uid       TEXT NOT NULL,
    member_version  INTEGER NOT NULL DEFAULT 1,
    announcement    TEXT NOT NULL DEFAULT '',
    announcement_at INTEGER NOT NULL DEFAULT 0,
    updated_at      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS group_members (
    group_id      TEXT NOT NULL REFERENCES groups(group_id) ON DELETE CASCADE,
    user_id       TEXT NOT NULL,
    role          TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    joined_at     INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
);

-- 5. 消息主表（msg_id 使用 ULID，天然按时间递增且全局唯一）
CREATE TABLE IF NOT EXISTS messages (
    msg_id        TEXT PRIMARY KEY,
    conv_id       TEXT NOT NULL REFERENCES conversations(conv_id) ON DELETE CASCADE,
    sender_uid    TEXT NOT NULL,
    sender_did    TEXT NOT NULL,
    msg_type      TEXT NOT NULL CHECK (msg_type IN ('text', 'image', 'file', 'folder', 'system')),
    content       TEXT NOT NULL,     -- 文本消息为纯文本；文件/图片消息为结构化 JSON
    reply_to_id   TEXT,
    status        TEXT NOT NULL CHECK (status IN ('sending', 'sent', 'delivered', 'read', 'recalled', 'failed')),
    created_at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_msg_conv_time ON messages(conv_id, created_at DESC);

-- 6. 全文检索虚拟表（配合 Rust 侧 CJK 插空分词，支持 1/2/多字中文与英文前缀检索）
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    msg_id UNINDEXED,
    conv_id UNINDEXED,
    searchable_text,
    tokenize = 'unicode61',
    prefix = '2 3'
);

-- 7. 文件传输与断点续传状态表（文件夹传输时 1 个 msg_id 对应多行 rel_path）
CREATE TABLE IF NOT EXISTS file_transfers (
    transfer_id   TEXT PRIMARY KEY,
    msg_id        TEXT NOT NULL REFERENCES messages(msg_id) ON DELETE CASCADE,
    direction     TEXT NOT NULL CHECK (direction IN ('send', 'recv')),
    peer_did      TEXT NOT NULL,
    file_name     TEXT NOT NULL,
    rel_path      TEXT NOT NULL DEFAULT '',  -- 文件夹传输时的相对路径（已安全清洗）
    total_size    INTEGER NOT NULL,
    chunk_size    INTEGER NOT NULL DEFAULT 1048576,
    blake3_hash   TEXT,
    local_path    TEXT NOT NULL,             -- 最终归档路径；传输中写 <local_path>.part
    chunk_bitmap  BLOB,                      -- bit=1 表示对应分片已校验落盘
    transferred   INTEGER NOT NULL DEFAULT 0,
    state         TEXT NOT NULL CHECK (state IN ('pending_manual', 'queued', 'transferring', 'paused', 'done', 'failed', 'canceled')),
    updated_at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ft_hash_done ON file_transfers(blake3_hash, state);
CREATE INDEX IF NOT EXISTS idx_ft_msg ON file_transfers(msg_id);

-- 8. 离线消息投递队列（目标上线时自动重试投递）
CREATE TABLE IF NOT EXISTS delivery_outbox (
    msg_id          TEXT NOT NULL REFERENCES messages(msg_id) ON DELETE CASCADE,
    target_user_id  TEXT NOT NULL,
    attempts        INTEGER NOT NULL DEFAULT 0,
    next_retry_at   INTEGER NOT NULL,
    created_at      INTEGER NOT NULL,
    PRIMARY KEY (msg_id, target_user_id)
);
CREATE INDEX IF NOT EXISTS idx_outbox_target ON delivery_outbox(target_user_id, next_retry_at);

-- 9. CAS 小媒体缓存索引（支持准确 LRU 淘汰与收藏保护）
CREATE TABLE IF NOT EXISTS cas_objects (
    hash             TEXT PRIMARY KEY,
    size_bytes       INTEGER NOT NULL,
    mime_type        TEXT NOT NULL DEFAULT 'application/octet-stream',
    is_pinned        INTEGER NOT NULL DEFAULT 0,
    last_accessed_at INTEGER NOT NULL,
    created_at       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cas_lru ON cas_objects(is_pinned, last_accessed_at ASC);

-- 10. 多端与群聊同步游标表
CREATE TABLE IF NOT EXISTS sync_cursors (
    scope_id      TEXT PRIMARY KEY,          -- 'self:<device_id>' 或 'grp:<group_id>'
    last_msg_ts   INTEGER NOT NULL DEFAULT 0,
    updated_at    INTEGER NOT NULL
);

-- 11. 会话草稿表（切换会话或销毁 WebView2 重建后草稿不丢失）
CREATE TABLE IF NOT EXISTS drafts (
    conv_id       TEXT PRIMARY KEY REFERENCES conversations(conv_id) ON DELETE CASCADE,
    content       TEXT NOT NULL,
    reply_to_id   TEXT,
    updated_at    INTEGER NOT NULL
);

-- 12. 群聊/单聊精细已读回执表（支撑群聊“已读人数 + 已读/未读成员名单”查询）
CREATE TABLE IF NOT EXISTS message_read_receipts (
    msg_id        TEXT NOT NULL REFERENCES messages(msg_id) ON DELETE CASCADE,
    user_id       TEXT NOT NULL,
    read_at       INTEGER NOT NULL,
    PRIMARY KEY (msg_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_read_receipts_msg ON message_read_receipts(msg_id);
```

> **本地访问密码（App Lock）安全存储与恢复说明**：用户开启客户端访问密码时，口令/PIN 经随机 16 字节盐与 `Argon2id` 派生验证哈希后保存于本地密钥文件（绝不存明文）；同时自动生成一段 **一次性 24 位恢复码**（其哈希同样经 `Argon2id` 独立存储）提示用户妥善记录，确保纯离线状态下忘记密码时可通过恢复码安全重置锁屏而不丢失聊天记录。界面处于锁屏状态时仅遮蔽 UI 与隐藏消息预览，`lm-core` 后台网络发现、消息收存、大文件断点续传与双网卡跃点中继照常运行。
>
> **按日历日期检索索引**：借助 `idx_msg_conv_time (conv_id, created_at DESC)`，提供按月查询某会话「有消息记录的日期集合」以及按指定日期毫秒区间直接跳转定位当日首条消息的接口。

## 5. 数据迁移、路径修改与备份恢复规范（默认必备能力）

1. **修改文件接收目录（`recv_dir`）**：
   - 用户可在设置页随时更改 `limes.toml` 中的 `storage.recv_dir`；默认立即对新接收文件生效，并可勾选“将历史已接收文件一并迁移至新目录”（后台带进度拷贝校验后再更新 `file_transfers.local_path`）。
2. **数据目录一键搬家（`<DataDir>` 迁移，如 C 盘迁至 D 盘）**：
   - 执行流程：暂停 `lm-core` 后台写队列 → 执行 `PRAGMA wal_checkpoint(TRUNCATE)` 确保主库落盘一致 → 带进度流式拷贝 `<DataDir>` 全部文件并校验字节数 → 原子更新 `%APPDATA%\Limes\bootstrap.toml` 中的数据目录指针 → 重连新库验证通过后提示用户是否清理旧目录（中途任何失败自动回退原目录，绝不丢数据）。
3. **聊天记录备份导出与跨电脑恢复/合并**：
   - **完整加密备份包（`.limes-backup`）**：通过 SQLite 在线快照 `VACUUM INTO` 导出一致性数据库 + `cas/` 小媒体（可选勾选“包含本机主身份密钥 `identity.key` 用于换机”，此时必须由用户输入临时口令经 Argon2id/HKDF + ChaCha20-Poly1305 加密）。
   - **跨机恢复与幂等合并**：在新电脑可选择「换机完整恢复」，或在已有数据的本机选择「合并历史记录」——按 `msg_id`（ULID）执行 `INSERT OR IGNORE` 无损去重合并、补齐缺失的会话与 `cas` 媒体并自动重建 `messages_fts` 索引。
   - **可读文档归档导出**：支持将指定单聊/群聊记录按时间范围导出为人类可读的 `Markdown` / `TXT` 归档文件。
4. **存储空间分析与一键清理**：
   - `lm-storage` 提供目录与分项体积统计接口（数据库 / CAS 媒体缓存 / 日志），支持一键清理未收藏的 CAS 缓存、清理历史日志与执行数据库 `VACUUM` 瘦身。
