-- Schema v7: Lossless incremental migration adding group profile fields
-- (`avatar_hash` and `description`) to `groups`.

ALTER TABLE groups ADD COLUMN avatar_hash TEXT;
ALTER TABLE groups ADD COLUMN description TEXT NOT NULL DEFAULT '';
