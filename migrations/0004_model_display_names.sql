ALTER TABLE connections ADD COLUMN model_names jsonb NOT NULL DEFAULT '{}'::jsonb;
