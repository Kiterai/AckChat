ALTER TABLE agents
    ADD COLUMN tool_context_turns integer NOT NULL DEFAULT 0 CHECK (tool_context_turns >= 0),
    ADD COLUMN tool_context_permanent boolean NOT NULL DEFAULT false,
    ADD COLUMN tool_history_enabled boolean NOT NULL DEFAULT true;

CREATE TABLE tool_transcripts (
    turn_id uuid PRIMARY KEY REFERENCES turns ON DELETE CASCADE,
    format text NOT NULL CHECK (format IN ('anthropic', 'responses', 'completions')),
    messages json NOT NULL
);

CREATE TABLE tool_runs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    turn_id uuid NOT NULL REFERENCES turns ON DELETE CASCADE,
    position integer NOT NULL,
    name text,
    label text NOT NULL,
    detail text,
    provider_id text,
    status text NOT NULL,
    result json,
    UNIQUE (turn_id, position),
    UNIQUE (turn_id, provider_id)
);

-- Earlier releases only saved display summaries.
INSERT INTO tool_runs (turn_id, position, name, label, detail, status)
SELECT t.id, entry.position, CASE
           WHEN entry.summary->>'label' = '過去の会話を検索' THEN 'search_conversation_history'
           WHEN entry.summary->>'label' LIKE '%検索' THEN 'web_search'
           WHEN entry.summary->>'label' = '時刻取得:' THEN 'get_current_time'
           WHEN entry.summary->>'label' = 'モデル取得:' THEN 'get_model_info'
           WHEN entry.summary->>'label' = 'Python実行' THEN 'python_run'
           WHEN entry.summary->>'label' = 'ファイル読込 read' THEN 'file_read'
           WHEN entry.summary->>'label' = 'ファイル読込 grep' THEN 'file_grep'
           WHEN entry.summary->>'label' = 'ファイル検索 glob' THEN 'file_glob'
           WHEN entry.summary->>'label' LIKE 'ファイル編集%' THEN 'file_edit'
           WHEN entry.summary->>'label' = 'ファイル保存' THEN 'file_save'
       END,
       entry.summary->>'label', left(entry.summary->>'detail', 1024),
       CASE WHEN entry.summary ? 'error' THEN 'error' ELSE 'unknown' END
FROM turns t
CROSS JOIN LATERAL jsonb_array_elements(t.tool_calls) WITH ORDINALITY AS entry(summary, position)
WHERE entry.summary->>'label' IS NOT NULL;
