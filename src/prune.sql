-- Keep unresolved conflicts outside both the time and capacity limits.
-- temp_store=FILE lets SQLite spill the window sort on a large archive.
CREATE TEMP TABLE IF NOT EXISTS expired(id TEXT PRIMARY KEY) WITHOUT ROWID;
DELETE FROM expired;
