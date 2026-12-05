ALTER TABLE turns
    ADD COLUMN model_display_name text,
    ADD COLUMN access text NOT NULL DEFAULT 'none',
    ADD COLUMN responded_at timestamptz;
