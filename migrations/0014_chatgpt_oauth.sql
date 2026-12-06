ALTER TABLE connections DROP CONSTRAINT connections_kind_check;
ALTER TABLE connections ADD CHECK (kind IN ('responses', 'anthropic', 'openai_oauth'));

CREATE TABLE chatgpt_host (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    host_id uuid NOT NULL,
    plan_welcome_shown boolean NOT NULL DEFAULT false
);

CREATE TABLE chatgpt_registrations (
    connection_id uuid PRIMARY KEY REFERENCES connections ON DELETE CASCADE,
    client_id text NOT NULL UNIQUE,
    subject text NOT NULL,
    email text,
    revision uuid NOT NULL,
    credentials bytea,
    status text NOT NULL CHECK (status IN ('connected', 'no_plan', 'signed_out', 'reauth')),
    CHECK (status = 'reauth' OR (credentials IS NOT NULL) = (status IN ('connected', 'no_plan')))
);

CREATE TABLE chatgpt_attempts (
    state text PRIMARY KEY,
    login_hash bytea NOT NULL UNIQUE REFERENCES logins ON DELETE CASCADE,
    browser_hash bytea NOT NULL,
    nonce text NOT NULL,
    verifier text NOT NULL,
    connection_id uuid REFERENCES chatgpt_registrations ON DELETE CASCADE,
    revision uuid,
    retry_client_id text,
    expires_at timestamptz NOT NULL DEFAULT now() + interval '10 minutes'
);
