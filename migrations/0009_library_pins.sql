ALTER TABLE session_groups ADD COLUMN pinned boolean NOT NULL DEFAULT false;
ALTER TABLE sessions ADD COLUMN pinned boolean NOT NULL DEFAULT false;
