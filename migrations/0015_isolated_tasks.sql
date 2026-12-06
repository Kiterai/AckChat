ALTER TABLE agents ADD COLUMN python_enabled boolean NOT NULL DEFAULT false;

CREATE TABLE turn_files (
    id uuid PRIMARY KEY,
    turn_id uuid NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    name text NOT NULL,
    content bytea NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX turn_files_by_turn ON turn_files (turn_id, created_at, id);

CREATE FUNCTION turn_file_list(target uuid) RETURNS jsonb
LANGUAGE sql STABLE AS $$
    SELECT COALESCE(jsonb_agg(jsonb_build_object(
        'id', id, 'name', name, 'size', octet_length(content)
    ) ORDER BY created_at, id), '[]'::jsonb)
    FROM turn_files WHERE turn_id = target
$$;
