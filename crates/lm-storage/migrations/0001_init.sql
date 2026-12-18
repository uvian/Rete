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
