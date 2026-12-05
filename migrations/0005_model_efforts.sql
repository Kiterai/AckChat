ALTER TABLE connections ADD COLUMN model_efforts jsonb NOT NULL DEFAULT '{}'::jsonb;
UPDATE connections SET models_expires_at = NULL;
