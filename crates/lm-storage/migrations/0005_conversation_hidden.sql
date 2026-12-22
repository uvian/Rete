-- Schema v5: Lossless incremental migration adding `conversations.is_hidden`.
-- Decouples hiding a conversation from clearing messages or deleting group metadata.

ALTER TABLE conversations ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 0;
