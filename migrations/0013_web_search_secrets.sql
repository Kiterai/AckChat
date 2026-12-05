CREATE TABLE web_search_secrets (
    provider text PRIMARY KEY CHECK (provider IN ('tavily', 'exa', 'firecrawl', 'brave')),
    secret bytea NOT NULL
);
