ALTER TABLE agents
    ADD COLUMN web_search_enabled boolean NOT NULL DEFAULT false,
    ADD COLUMN web_search_provider text NOT NULL DEFAULT 'tavily'
        CHECK (web_search_provider IN ('tavily', 'exa', 'firecrawl', 'brave', 'native'));
