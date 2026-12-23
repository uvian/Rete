-- Schema v6: Lossless incremental migration adding `file_transfers.hidden_in_center`.
-- Soft-hides cleared records in Transfer Center while keeping chat images, file cards,
-- media library, global search, and multi-device on-demand pulls completely intact.

ALTER TABLE file_transfers ADD COLUMN hidden_in_center INTEGER NOT NULL DEFAULT 0;
