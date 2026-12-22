-- Schema v4: Lossless incremental migration adding monotonic local sort/display timestamp `sort_ts`.
-- Keeps `created_at` untouched (sender origin timestamp) for `SyncBatch` compatibility.

ALTER TABLE messages ADD COLUMN sort_ts INTEGER NOT NULL DEFAULT 0;
UPDATE messages SET sort_ts = created_at WHERE sort_ts = 0;
CREATE INDEX IF NOT EXISTS idx_msg_conv_sort ON messages(conv_id, sort_ts DESC, msg_id DESC);
