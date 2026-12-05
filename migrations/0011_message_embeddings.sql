CREATE EXTENSION IF NOT EXISTS vector;

CREATE TABLE message_embedding_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    turn_id uuid NOT NULL REFERENCES turns ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('user', 'assistant')),
    next_attempt_at timestamptz DEFAULT now(),
    UNIQUE (turn_id, role)
);

CREATE INDEX message_embedding_pending
    ON message_embedding_jobs (next_attempt_at, id) WHERE next_attempt_at IS NOT NULL;

CREATE TABLE message_embeddings (
    job_id bigint NOT NULL REFERENCES message_embedding_jobs ON DELETE CASCADE,
    start_byte integer NOT NULL CHECK (start_byte >= 0),
    embedding vector(384) NOT NULL,
    PRIMARY KEY (job_id, start_byte)
);

CREATE FUNCTION enqueue_message_embeddings() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    old_answer text;
    new_answer text;
BEGIN
    IF TG_OP = 'INSERT' OR NEW.prompt IS DISTINCT FROM OLD.prompt THEN
        DELETE FROM message_embedding_jobs WHERE turn_id = NEW.id AND role = 'user';
        IF NEW.prompt <> '' THEN
            INSERT INTO message_embedding_jobs (turn_id, role) VALUES (NEW.id, 'user');
        END IF;
    END IF;

    -- Treat an answer as absent while it is still being streamed.
    old_answer := CASE WHEN TG_OP = 'UPDATE' AND OLD.state <> 'running' THEN OLD.answer END;
    new_answer := CASE WHEN NEW.state <> 'running' THEN NEW.answer END;
    IF new_answer IS DISTINCT FROM old_answer THEN
        DELETE FROM message_embedding_jobs WHERE turn_id = NEW.id AND role = 'assistant';
        IF new_answer <> '' THEN
            INSERT INTO message_embedding_jobs (turn_id, role) VALUES (NEW.id, 'assistant');
        END IF;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER enqueue_message_embeddings
    AFTER INSERT OR UPDATE OF prompt, answer, state ON turns
    FOR EACH ROW EXECUTE FUNCTION enqueue_message_embeddings();

INSERT INTO message_embedding_jobs (turn_id, role)
SELECT id, 'user' FROM turns WHERE prompt <> ''
UNION ALL
SELECT id, 'assistant' FROM turns WHERE state <> 'running' AND answer <> '';
