use serde_json::{Value, json};
use std::time::Duration;

const RESULT_LIMIT: usize = 5;

pub async fn search(http: &reqwest::Client, provider: &str, query: &str) -> Value {
    match fetch(http, provider, query.trim()).await {
        Ok(results) => json!({ "results": results }),
        Err(error) => json!({ "error": error }),
    }
}

async fn fetch(
    http: &reqwest::Client,
    provider: &str,
    query: &str,
) -> Result<Vec<Value>, &'static str> {
    if query.is_empty() || query.chars().count() > 400 {
        return Err("Provide a non-empty search query of at most 400 characters");
    }
    let key_name = match provider {
        "tavily" => "TAVILY_API_KEY",
        "exa" => "EXA_API_KEY",
        "firecrawl" => "FIRECRAWL_API_KEY",
        "brave" => "BRAVE_SEARCH_API_KEY",
        _ => return Err("Unsupported search provider"),
    };
    let key = std::env::var(key_name)
        .ok()
        .filter(|key| !key.trim().is_empty())
        .ok_or("The server has no API key for the selected search provider")?;
    let request = match provider {
        "tavily" => http
            .post("https://api.tavily.com/search")
            .bearer_auth(key.trim())
            .json(&json!({ "query": query, "max_results": RESULT_LIMIT })),
        "exa" => http
            .post("https://api.exa.ai/search")
            .header("x-api-key", key.trim())
            .json(&json!({
                "query": query, "numResults": RESULT_LIMIT,
                "contents": { "text": { "maxCharacters": 1000 } }
            })),
        "firecrawl" => http
            .post("https://api.firecrawl.dev/v2/search")
            .bearer_auth(key.trim())
            .json(&json!({ "query": query, "limit": RESULT_LIMIT })),
        "brave" => http
            .get("https://api.search.brave.com/res/v1/web/search")
            .header("X-Subscription-Token", key.trim())
            .query(&[("q", query), ("count", "5"), ("result_filter", "web")]),
        _ => return Err("Unsupported search provider"),
    };
    let mut response = request
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "The search provider did not return a successful response")?;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Search response interrupted")?
    {
        if body.len() + chunk.len() > 1024 * 1024 {
            return Err("Search response too large");
        }
        body.extend_from_slice(&chunk);
    }
    let payload = serde_json::from_slice(&body).map_err(|_| "Invalid search response")?;
    normalize(provider, &payload)
}

fn normalize(provider: &str, payload: &Value) -> Result<Vec<Value>, &'static str> {
    let (path, snippet) = match provider {
        "tavily" => ("/results", "content"),
        "exa" => ("/results", "text"),
        "firecrawl" => ("/data/web", "description"),
        "brave" if payload.get("web").is_none() && payload["type"] == "search" => {
            return Ok(vec![]);
        }
        "brave" => ("/web/results", "description"),
        _ => return Err("Unsupported search provider"),
    };
    let entries = payload
        .pointer(path)
        .and_then(Value::as_array)
        .ok_or("Invalid search response")?;
    Ok(entries
        .iter()
        .filter_map(|entry| {
            let url = entry["url"].as_str()?;
            let parsed = reqwest::Url::parse(url).ok()?;
            if !matches!(parsed.scheme(), "http" | "https") || url.len() > 2048 {
                return None;
            }
            Some(json!({
                "url": url,
                "title": entry["title"].as_str().unwrap_or_default().chars().take(300).collect::<String>(),
                "snippet": entry[snippet].as_str().unwrap_or_default().chars().take(1000).collect::<String>()
            }))
        })
        .take(RESULT_LIMIT)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_each_provider_response() {
        let base = json!({ "title": "Example", "url": "https://example.com" });
        let entry = |field: &str| {
            let mut entry = base.clone();
            entry[field] = json!("Search snippet");
            entry
        };
        let expected = json!({ "title": "Example", "url": "https://example.com", "snippet": "Search snippet" });
        for (provider, payload) in [
            ("tavily", json!({ "results": [entry("content")] })),
            ("exa", json!({ "results": [entry("text")] })),
            (
                "firecrawl",
                json!({ "data": { "web": [entry("description")] } }),
            ),
            (
                "brave",
                json!({ "web": { "results": [entry("description")] } }),
            ),
        ] {
            assert_eq!(normalize(provider, &payload).unwrap(), [expected.clone()]);
        }
        assert!(
            normalize("brave", &json!({"type": "search"}))
                .unwrap()
                .is_empty()
        );
        assert!(
            normalize("tavily", &json!({"results": [{"url": "file:///tmp/file"}]}))
                .unwrap()
                .is_empty()
        );
    }
}
