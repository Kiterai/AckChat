ALTER TABLE sessions ADD COLUMN import_source text, ADD COLUMN import_id text;
CREATE UNIQUE INDEX sessions_import_origin ON sessions (import_source, import_id);
