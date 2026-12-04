CREATE TABLE account (
    id integer PRIMARY KEY CHECK (id = 1),
    email text NOT NULL,
    password text NOT NULL
);

CREATE TABLE logins (
    token_hash bytea PRIMARY KEY,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '7 days'
);

CREATE TABLE session_groups (
    id uuid PRIMARY KEY,
    name text NOT NULL,
    position bigint NOT NULL
);

CREATE TABLE sessions (
    id uuid PRIMARY KEY,
    group_id uuid REFERENCES session_groups ON DELETE SET NULL,
    name text NOT NULL,
    manual_name boolean NOT NULL DEFAULT false,
    position bigint NOT NULL
);

CREATE TABLE connections (
    id uuid PRIMARY KEY,
    kind text NOT NULL CHECK (kind IN ('responses', 'anthropic')),
    base text NOT NULL,
    secret bytea NOT NULL,
    models text[] NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE agents (
    id uuid PRIMARY KEY,
    name text NOT NULL,
    backend text NOT NULL CHECK (backend IN ('api', 'codex', 'claude', 'gemini', 'opencode')),
    system_prompt text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE turns (
    id uuid PRIMARY KEY,
    session_id uuid NOT NULL REFERENCES sessions ON DELETE CASCADE,
    parent_id uuid,
    ordinal bigint GENERATED ALWAYS AS IDENTITY,
    prompt text NOT NULL,
    answer text NOT NULL DEFAULT '',
    state text NOT NULL CHECK (state IN ('running', 'done', 'error')),
    error text,
    agent jsonb NOT NULL,
    connection_id uuid NOT NULL,
    model text NOT NULL,
    effort text NOT NULL,
    elapsed_ms bigint,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (session_id, id),
    FOREIGN KEY (session_id, parent_id) REFERENCES turns (session_id, id)
);

CREATE INDEX turns_session ON turns (session_id, ordinal);
CREATE UNIQUE INDEX one_running_turn ON turns (session_id) WHERE state = 'running';
