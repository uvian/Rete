-- Schema v2: Lossless incremental migration for Fix-4 (Reactions & Custom Stickers)
-- and Fix-5 (Workbench Clipboard History & Quick Phrases).
-- Strictly preserves `messages` and `messages_fts` without rebuilding or dropping tables.

-- 1. Extend `messages` with nullable JSON metadata (stickers, polls, ack cards, etc.)
ALTER TABLE messages ADD COLUMN extra_json TEXT;

-- 2. Telegram-style message emoji reactions (supports multi-device sync dedup & tombstones)
CREATE TABLE IF NOT EXISTS message_reactions (
    msg_id      TEXT NOT NULL REFERENCES messages(msg_id) ON DELETE CASCADE,
    user_id     TEXT NOT NULL,
    emoji       TEXT NOT NULL,
    removed     INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (msg_id, user_id, emoji)
);
CREATE INDEX IF NOT EXISTS idx_reactions_msg ON message_reactions(msg_id, removed);
CREATE INDEX IF NOT EXISTS idx_reactions_updated ON message_reactions(updated_at);

-- 3. Custom sticker library backed by pinned CAS hashes
CREATE TABLE IF NOT EXISTS custom_stickers (
    sticker_id  TEXT PRIMARY KEY,
    cas_hash    TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL DEFAULT '',
    mime_type   TEXT NOT NULL DEFAULT 'image/png',
    width       INTEGER NOT NULL DEFAULT 0,
    height      INTEGER NOT NULL DEFAULT 0,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_stickers_sort ON custom_stickers(sort_order ASC, created_at DESC);

-- 4. Workbench local clipboard history (pre-provisioned for Fix-5 to avoid consecutive schema bumps)
CREATE TABLE IF NOT EXISTS clipboard_history (
    entry_id     TEXT PRIMARY KEY,
    content_kind TEXT NOT NULL CHECK (content_kind IN ('text', 'image')),
    text_content TEXT NOT NULL DEFAULT '',
    cas_hash     TEXT,
    content_hash TEXT NOT NULL,
    byte_size    INTEGER NOT NULL DEFAULT 0,
    is_pinned    INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_clip_order ON clipboard_history(is_pinned DESC, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_clip_hash ON clipboard_history(content_hash);

-- 5. Workbench quick phrases library (pre-provisioned for Fix-5)
CREATE TABLE IF NOT EXISTS quick_phrases (
    phrase_id   TEXT PRIMARY KEY,
    category    TEXT NOT NULL DEFAULT '常用',
    title       TEXT NOT NULL DEFAULT '',
    content     TEXT NOT NULL,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    use_count   INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_phrases_order ON quick_phrases(category ASC, sort_order ASC, updated_at DESC);
