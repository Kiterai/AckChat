ALTER TABLE agents
    ADD COLUMN time_info boolean NOT NULL DEFAULT false,
    ADD COLUMN model_info boolean NOT NULL DEFAULT false;
