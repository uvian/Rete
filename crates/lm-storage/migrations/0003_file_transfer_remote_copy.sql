-- Schema v3: Lossless incremental migration tracking whether a sent file transfer
-- has been completely received and persisted on at least one other device.
-- Strictly preserves existing `file_transfers`, `messages`, and `messages_fts` rows.

ALTER TABLE file_transfers ADD COLUMN has_remote_copy INTEGER NOT NULL DEFAULT 0;
