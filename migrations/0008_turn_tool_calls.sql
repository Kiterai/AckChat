ALTER TABLE turns ADD COLUMN tool_calls jsonb NOT NULL DEFAULT '[]'::jsonb;
