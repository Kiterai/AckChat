use crate::{App, Error, Result, chatgpt};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, OsRng, rand_core::RngCore},
};
use futures_util::{StreamExt, TryStreamExt, stream};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as SqlJson;
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{self, Write},
    time::Duration,
};
use uuid::Uuid;

pub fn env_value<T: std::str::FromStr>(
    name: &'static str,
    default: T,
    valid: impl FnOnce(&T) -> bool,
) -> std::result::Result<T, String> {
    let value = match env::var(name) {
        Ok(text) => text.parse().map_err(|_| format!("{name} の値が無効です"))?,
        Err(env::VarError::NotPresent) => default,
        Err(_) => return Err(format!("{name} の値が無効です")),
    };
    if valid(&value) {
        Ok(value)
    } else {
        Err(format!("{name} の値が範囲外です"))
    }
}

pub fn load_cipher(path: &str) -> io::Result<XChaCha20Poly1305> {
    let key = match fs::read(path) {
        Ok(key) => key,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut key = vec![0; 32];
            OsRng.fill_bytes(&mut key);
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path)?;
            file.write_all(&key)?;
            file.sync_all()?;
            key
        }
        Err(error) => return Err(error),
    };
    XChaCha20Poly1305::new_from_slice(&key)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "接続用の暗号鍵が無効です"))
}

pub fn parse_base(input: &str) -> Option<Url> {
    let url = Url::parse(input.trim_end_matches('/')).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

pub fn seal(app: &App, secret: &str) -> Result<Vec<u8>> {
    let mut nonce = [0; 24];
    OsRng.fill_bytes(&mut nonce);
    let encrypted = app
        .cipher
        .encrypt(XNonce::from_slice(&nonce), secret.as_bytes())
        .map_err(|_| {
            Error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "接続情報を保存できません",
            )
        })?;
    Ok([nonce.as_slice(), encrypted.as_slice()].concat())
}

pub fn unseal(app: &App, secret: &[u8]) -> Option<String> {
    let (nonce, encrypted) = secret.split_at_checked(24)?;
    String::from_utf8(
        app.cipher
            .decrypt(XNonce::from_slice(nonce), encrypted)
            .ok()?,
    )
    .ok()
}

#[derive(Deserialize, Serialize, sqlx::FromRow)]
pub struct Agent {
    pub name: String,
    pub backend: String,
    pub system_prompt: String,
    #[serde(default)]
    pub tool_context_turns: i32,
    #[serde(default)]
    pub tool_context_permanent: bool,
    #[serde(default = "default_tool_history_enabled")]
    pub tool_history_enabled: bool,
    #[serde(default)]
    pub time_info: bool,
    #[serde(default)]
    pub model_info: bool,
    #[serde(default)]
    pub python_enabled: bool,
    #[serde(default)]
    pub web_search_enabled: bool,
    #[serde(default = "default_web_search_provider")]
    pub web_search_provider: String,
}

fn default_web_search_provider() -> String {
    "tavily".into()
}

fn default_tool_history_enabled() -> bool {
    true
}

impl Agent {
    fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 120
            || !matches!(
                self.backend.as_str(),
                "api" | "codex" | "claude" | "gemini" | "opencode"
            )
        {
            return Err(Error::bad("エージェント名とバックエンドを確認してください"));
        }
        if self.tool_context_turns < 0 {
            return Err(Error::bad(
                "Tool Callのコンテキスト保持は0ターン以上にしてください",
            ));
        }
        if !matches!(
            self.web_search_provider.as_str(),
            "tavily" | "exa" | "firecrawl" | "brave" | "native"
        ) {
            return Err(Error::bad("Web検索の提供元を確認してください"));
        }
        Ok(())
    }
}

pub async fn settings(State(app): State<App>) -> Result<Json<Value>> {
    let agents: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(a) - 'created_at' FROM agents a ORDER BY created_at, id",
    )
    .fetch_all(&app.db)
    .await?;
    let expired: Vec<Uuid> = sqlx::query_scalar(
        "SELECT c.id FROM connections c LEFT JOIN chatgpt_registrations g ON g.connection_id = c.id
         WHERE (models_expires_at IS NULL OR models_expires_at <= now())
           AND (c.kind <> 'openai_oauth' OR g.status = 'connected')",
    )
    .fetch_all(&app.db)
    .await?;
    stream::iter(expired)
        .map(|id| {
            let app = &app;
            async move {
                match refresh_models(app, id).await {
                    Err(Error(StatusCode::BAD_GATEWAY, _)) => Ok(()),
                    result => result,
                }
            }
        })
        .buffer_unordered(4)
        .try_for_each(|()| async { Ok(()) })
        .await?;
    let connections: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id', id, 'kind', kind, 'base', base,
            'chatgpt_email', g.email, 'chatgpt_status', g.status,
            'models', CASE WHEN models_expires_at > now() AND (kind <> 'openai_oauth' OR g.status = 'connected')
                       THEN models ELSE ARRAY[]::text[] END,
            'model_names', CASE WHEN models_expires_at > now() THEN model_names ELSE '{}'::jsonb END,
            'model_efforts', CASE WHEN models_expires_at > now() THEN model_efforts ELSE '{}'::jsonb END)
         FROM connections c LEFT JOIN chatgpt_registrations g ON g.connection_id = c.id ORDER BY created_at, id",
    )
    .fetch_all(&app.db)
    .await?;
    let recent: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('agent_id', agent->>'id', 'connection_id', connection_id, 'model', model)
         FROM turns GROUP BY agent->>'id', connection_id, model ORDER BY max(ordinal) DESC")
        .fetch_all(&app.db).await?;
    let web_search_providers = crate::web_search::configured(&app).await?;
    Ok(Json(json!({
        "agents": agents, "connections": connections, "recent": recent,
        "chatgpt_origin": app.chatgpt_callback.origin().ascii_serialization(),
        "web_search_providers": web_search_providers,
        "history_search_available": app.embeddings.is_some()
    })))
}

pub async fn create_agent(State(app): State<App>, Json(agent): Json<Agent>) -> Result<StatusCode> {
    agent.validate()?;
    sqlx::query(
        "INSERT INTO agents (id, name, backend, system_prompt, time_info, model_info,
                               web_search_enabled, web_search_provider, python_enabled,
                               tool_context_turns, tool_context_permanent, tool_history_enabled)
                   VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(Uuid::new_v4())
    .bind(agent.name.trim())
    .bind(&agent.backend)
    .bind(agent.system_prompt)
    .bind(agent.backend == "api" && agent.time_info)
    .bind(agent.backend == "api" && agent.model_info)
    .bind(agent.backend == "api" && agent.web_search_enabled)
    .bind(agent.web_search_provider)
    .bind(agent.backend == "api" && agent.python_enabled)
    .bind(agent.tool_context_turns)
    .bind(agent.tool_context_permanent)
    .bind(agent.tool_history_enabled)
    .execute(&app.db)
    .await?;
    Ok(StatusCode::CREATED)
}

pub async fn update_agent(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(agent): Json<Agent>,
) -> Result<StatusCode> {
    agent.validate()?;
    if sqlx::query(
        "UPDATE agents SET name = $2, backend = $3, system_prompt = $4,
                           time_info = $5, model_info = $6,
                            web_search_enabled = $7, web_search_provider = $8,
                             python_enabled = $9, tool_context_turns = $10,
                             tool_context_permanent = $11, tool_history_enabled = $12 WHERE id = $1",
    )
    .bind(id)
    .bind(agent.name.trim())
    .bind(&agent.backend)
    .bind(agent.system_prompt)
    .bind(agent.backend == "api" && agent.time_info)
    .bind(agent.backend == "api" && agent.model_info)
    .bind(agent.backend == "api" && agent.web_search_enabled)
    .bind(agent.web_search_provider)
    .bind(agent.backend == "api" && agent.python_enabled)
    .bind(agent.tool_context_turns)
    .bind(agent.tool_context_permanent)
    .bind(agent.tool_history_enabled)
    .execute(&app.db)
    .await?
    .rows_affected()
        == 0
    {
        return Err(Error::missing());
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_agent(State(app): State<App>, Path(id): Path<Uuid>) -> Result<StatusCode> {
    sqlx::query("DELETE FROM agents WHERE id = $1")
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct ConnectionInput {
    kind: String,
    #[serde(default)]
    base: String,
    key: String,
}

#[derive(sqlx::FromRow)]
pub struct Connection {
    pub kind: String,
    pub base: String,
    pub secret: Vec<u8>,
    pub models: Vec<String>,
    pub model_names: SqlJson<BTreeMap<String, String>>,
    pub model_efforts: SqlJson<BTreeMap<String, ModelEffort>>,
}

impl Connection {
    pub fn allowed(&self, app: &App) -> bool {
        match self.kind.as_str() {
            "anthropic" => true,
            "openai_oauth" => self.base == chatgpt::BASE,
            _ => parse_base(&self.base).is_some_and(|base| app.allowed_bases.contains(&base)),
        }
    }
}

#[derive(Deserialize)]
struct ModelPage {
    data: Vec<ListedModel>,
    #[serde(default)]
    has_more: bool,
    last_id: Option<String>,
}

#[derive(Deserialize)]
struct ListedModel {
    id: String,
    #[serde(default)]
    display_name: Value,
    #[serde(default)]
    capabilities: Value,
}

#[derive(Deserialize)]
struct ChatGptModelPage {
    models: Vec<ChatGptModel>,
}

#[derive(Deserialize)]
struct ChatGptModel {
    slug: String,
    #[serde(default)]
    display_name: Value,
    visibility: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ModelEffort {
    pub options: Vec<String>,
    pub adaptive_thinking: bool,
}

impl ModelEffort {
    pub fn resolve<'a>(&self, effort: &'a str) -> Result<Option<&'a str>> {
        if effort == "default" {
            return Ok(self
                .options
                .iter()
                .any(|option| option == "none")
                .then_some("none"));
        }
        if effort != "none" && self.options.iter().any(|option| option == effort) {
            return Ok(Some(effort));
        }
        Err(Error::bad(
            "このモデルでは指定したエフォートを利用できません",
        ))
    }
}

#[derive(Default)]
struct ModelCatalog {
    ids: Vec<String>,
    names: BTreeMap<String, String>,
    efforts: BTreeMap<String, ModelEffort>,
}

// OpenAI's Models API does not list effort levels. Use the documented model families,
// including their dated snapshots, and leave unknown models at the provider default.
fn openai_efforts(model: &str) -> &'static [&'static str] {
    let family = model
        .split_at_checked(model.len().saturating_sub(11))
        .filter(|(_, suffix)| {
            suffix.len() == 11
                && suffix.bytes().enumerate().all(|(index, byte)| {
                    if matches!(index, 0 | 5 | 8) {
                        byte == b'-'
                    } else {
                        byte.is_ascii_digit()
                    }
                })
        })
        .map_or(model, |(family, _)| family);
    match family {
        "gpt-5" => &["minimal", "low", "medium", "high"],
        "gpt-5-mini" | "gpt-5-nano" | "o1" | "o1-pro" | "o3" | "o3-mini" | "o3-pro" | "o4-mini"
        | "gpt-5-codex" | "gpt-5.1-codex" => &["low", "medium", "high"],
        "gpt-5-pro" => &["high"],
        "gpt-5.1-codex-mini" => &["medium", "high"],
        "gpt-5.1" => &["none", "low", "medium", "high"],
        "gpt-5.1-codex-max" | "gpt-5.2-codex" | "gpt-5.3-codex" => {
            &["low", "medium", "high", "xhigh"]
        }
        "gpt-5.2-pro" | "gpt-5.4-pro" | "gpt-5.5-pro" => &["medium", "high", "xhigh"],
        "gpt-5.2" | "gpt-5.4" | "gpt-5.4-mini" | "gpt-5.4-nano" | "gpt-5.5" => {
            &["none", "low", "medium", "high", "xhigh"]
        }
        "gpt-5.6" | "gpt-5.6-sol" | "gpt-5.6-terra" | "gpt-5.6-luna" | "gpt-6-sol"
        | "gpt-6-terra" | "gpt-6-luna" | "gpt-6.1-terra" => {
            &["none", "low", "medium", "high", "xhigh", "max"]
        }
        "gpt-6-astra" | "gpt-6.1-sol" | "gpt-6.2-astra" | "gpt-6.2-sol" => {
            &["low", "medium", "high", "xhigh", "max"]
        }
        _ => &[],
    }
}

impl ModelCatalog {
    fn chatgpt(page: ChatGptModelPage) -> Self {
        let mut catalog = Self::default();
        for model in page.models {
            if model.visibility == "list"
                && !model.slug.is_empty()
                && !model.slug.contains('\0')
                && !catalog.names.contains_key(&model.slug)
            {
                catalog.insert(
                    "openai_oauth",
                    chatgpt::BASE,
                    ListedModel {
                        id: model.slug,
                        display_name: model.display_name,
                        capabilities: Value::Null,
                    },
                );
            }
        }
        catalog
    }

    fn insert(&mut self, kind: &str, base: &str, model: ListedModel) {
        let name = match kind {
            "anthropic" | "openai_oauth" => model
                .display_name
                .as_str()
                .filter(|name| !name.trim().is_empty() && !name.contains('\0'))
                .map(str::to_owned)
                .unwrap_or_else(|| model.id.clone()),
            _ => model.id.clone(),
        };
        let effort = match kind {
            "anthropic" => {
                let capability = &model.capabilities["effort"];
                let options = ["low", "medium", "high", "xhigh", "max"]
                    .into_iter()
                    .filter(|level| {
                        capability["supported"] == true && capability[*level]["supported"] == true
                    })
                    .map(str::to_owned)
                    .collect();
                ModelEffort {
                    options,
                    adaptive_thinking: model.capabilities["thinking"]["types"]["adaptive"]["supported"]
                        == true,
                }
            }
            "openai_oauth" | "responses"
                if kind == "openai_oauth"
                    || base.trim_end_matches('/') == "https://api.openai.com/v1" =>
            {
                ModelEffort {
                    options: openai_efforts(&model.id)
                        .iter()
                        .map(|level| (*level).to_owned())
                        .collect(),
                    ..ModelEffort::default()
                }
            }
            _ => ModelEffort::default(),
        };
        self.names.insert(model.id.clone(), name);
        if !effort.options.is_empty() {
            self.efforts.insert(model.id.clone(), effort);
        }
        self.ids.push(model.id);
    }
}

async fn fetch_models(app: &App, kind: &str, base: &str, key: &str) -> Result<ModelCatalog> {
    let failure = || {
        Error(
            StatusCode::BAD_GATEWAY,
            "接続先からモデル一覧を取得できません",
        )
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        let endpoint = format!("{}/models", base.trim_end_matches('/'));
        let mut models = ModelCatalog::default();
        let mut seen_models = HashSet::new();
        let mut seen_cursors = HashSet::new();
        let mut request = app.http.get(&endpoint);
        loop {
            let page = if kind == "anthropic" {
                request
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01")
            } else {
                request.bearer_auth(key)
            }
            .send()
            .await
            .map_err(|_| failure())?;
            if kind == "openai_oauth" && page.status() == StatusCode::UNAUTHORIZED {
                return Err(Error(
                    StatusCode::UNAUTHORIZED,
                    "ChatGPT の接続が失効しました",
                ));
            }
            if !page.status().is_success() {
                return Err(failure());
            }
            if kind == "openai_oauth" {
                let page = page.json().await.map_err(|_| failure())?;
                return Ok(ModelCatalog::chatgpt(page));
            }
            let page: ModelPage = page.json().await.map_err(|_| failure())?;
            for model in page.data {
                if model.id.is_empty() || model.id.contains('\0') {
                    return Err(failure());
                }
                if seen_models.insert(model.id.clone()) {
                    models.insert(kind, base, model);
                }
            }
            if kind != "anthropic" || !page.has_more {
                return Ok(models);
            }
            let cursor = page
                .last_id
                .filter(|id| !id.is_empty() && seen_cursors.insert(id.clone()))
                .ok_or_else(failure)?;
            request = app.http.get(&endpoint).query(&[("after_id", cursor)]);
        }
    })
    .await
    .map_err(|_| failure())?
}

pub async fn refresh_models(app: &App, id: Uuid) -> Result<()> {
    // Commit any rotated OAuth tokens before fetching models, even if that request fails.
    let oauth_expired: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM connections c JOIN chatgpt_registrations g ON g.connection_id = c.id
         WHERE c.id = $1 AND g.status = 'connected' AND (models_expires_at IS NULL OR models_expires_at <= now()))",
    ).bind(id).fetch_one(&app.db).await?;
    if oauth_expired {
        match chatgpt::access_token(app, id).await {
            Err(Error(StatusCode::NOT_FOUND, _)) => return Ok(()),
            result => {
                result?;
            }
        }
    }
    let mut tx = app.db.begin().await?;
    // Expired rows are locked so concurrent requests share the same successful refresh.
    let expired: Option<Connection> = sqlx::query_as(
        "SELECT kind, base, secret, models, model_names, model_efforts FROM connections
         WHERE id = $1 AND (models_expires_at IS NULL OR models_expires_at <= now())
           AND (kind <> 'openai_oauth' OR EXISTS (SELECT 1 FROM chatgpt_registrations
                 WHERE connection_id = $1 AND status = 'connected'))
         FOR NO KEY UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(connection) = expired.filter(|connection| connection.allowed(app)) {
        let key = if connection.kind == "openai_oauth" {
            chatgpt::cached_token(app, &mut tx, id).await?
        } else {
            unseal(app, &connection.secret)
                .ok_or(Error(StatusCode::BAD_GATEWAY, "接続情報を復号できません"))?
        };
        let models = match fetch_models(app, &connection.kind, &connection.base, &key).await {
            Err(Error(StatusCode::UNAUTHORIZED, message)) => {
                chatgpt::reject_token(app, &mut tx, id, &key).await?;
                tx.commit().await?;
                return Err(Error(StatusCode::BAD_GATEWAY, message));
            }
            result => result?,
        };
        sqlx::query(
            "UPDATE connections SET models = $2, model_names = $3, model_efforts = $4,
                    models_expires_at = clock_timestamp() + interval '1 hour'
             WHERE id = $1",
        )
        .bind(id)
        .bind(models.ids)
        .bind(SqlJson(models.names))
        .bind(SqlJson(models.efforts))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn create_connection(
    State(app): State<App>,
    Json(input): Json<ConnectionInput>,
) -> Result<StatusCode> {
    let base = match input.kind.as_str() {
        "anthropic" => "https://api.anthropic.com/v1".to_owned(),
        "responses" => parse_base(input.base.trim())
            .filter(|base| app.allowed_bases.contains(base))
            .ok_or(Error::bad("設置者が許可した base URL を指定してください"))?
            .to_string(),
        _ => return Err(Error::bad("接続の種類が無効です")),
    };
    if input.key.is_empty() || !input.key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Error::bad("APIキーを確認してください"));
    }
    let models = fetch_models(&app, &input.kind, &base, &input.key).await?;
    sqlx::query(
        "INSERT INTO connections (id, kind, base, secret, models, model_names, model_efforts, models_expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, clock_timestamp() + interval '1 hour')",
    )
    .bind(Uuid::new_v4())
    .bind(input.kind)
    .bind(base)
    .bind(seal(&app, &input.key)?)
    .bind(models.ids)
    .bind(SqlJson(models.names))
    .bind(SqlJson(models.efforts))
    .execute(&app.db)
    .await?;
    Ok(StatusCode::CREATED)
}

pub async fn remove_connection(State(app): State<App>, Path(id): Path<Uuid>) -> Result<StatusCode> {
    let mut tx = app.db.begin().await?;
    let kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM connections WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if kind.as_deref() == Some("openai_oauth")
        && sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM chatgpt_registrations WHERE connection_id = $1 AND credentials IS NOT NULL)",
        ).bind(id).fetch_one(&mut *tx).await?
    {
        return Err(Error::bad("ChatGPT からログアウトしてから接続を削除してください"));
    }
    sqlx::query("DELETE FROM connections WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chatgpt_lists_visible_slugs_in_server_order() {
        let catalog = ModelCatalog::chatgpt(
            serde_json::from_value(json!({
                "models": [
                    {"slug": "gpt-6.2-sol", "display_name": "GPT-6.2 Sol", "visibility": "list"},
                    {"slug": "hidden", "display_name": "Hidden", "visibility": "hide"},
                    {"slug": "gpt-6.1-sol", "display_name": "GPT-6.1 Sol", "visibility": "list"}
                ]
            }))
            .unwrap(),
        );
        assert_eq!(catalog.ids, ["gpt-6.2-sol", "gpt-6.1-sol"]);
        assert_eq!(catalog.names["gpt-6.2-sol"], "GPT-6.2 Sol");
        assert!(
            catalog.efforts["gpt-6.2-sol"]
                .options
                .iter()
                .any(|option| option == "high")
        );
    }

    #[test]
    fn openai_uses_model_ids_and_limits_effort_to_the_official_endpoint() {
        let listed_model = || {
            serde_json::from_value(json!({
                "id": "gpt-5.5-2026-04-23",
                "display_name": "Other name",
            }))
            .unwrap()
        };
        let id = "gpt-5.5-2026-04-23";
        let mut catalog = ModelCatalog::default();
        catalog.insert("responses", "https://api.openai.com/v1/", listed_model());
        assert_eq!(catalog.names[id], id);
        let effort = &catalog.efforts[id];
        assert!(matches!(effort.resolve("default"), Ok(Some("none"))));
        assert!(matches!(effort.resolve("xhigh"), Ok(Some("xhigh"))));
        assert!(effort.resolve("max").is_err());
        assert!(effort.resolve("none").is_err());

        let mut compatible = ModelCatalog::default();
        compatible.insert("responses", "https://compatible.example/v1", listed_model());
        assert_eq!(compatible.names[id], id);
        assert!(compatible.efforts.is_empty());

        let mut oauth = ModelCatalog::default();
        oauth.insert("openai_oauth", "", listed_model());
        assert_eq!(oauth.names[id], "Other name");
        assert_eq!(oauth.efforts[id].options, effort.options);
    }

    #[test]
    fn anthropic_uses_only_supported_effort_levels() {
        let page: ModelPage = serde_json::from_value(json!({
            "data": [
                {
                    "id": "available",
                    "display_name": "Claude",
                    "capabilities": {
                        "effort": { "supported": true, "low": {"supported": true}, "max": {"supported": false} },
                        "thinking": { "types": {"adaptive": {"supported": true}} },
                    },
                },
                { "id": "legacy" },
            ]
        }))
        .unwrap();
        let mut catalog = ModelCatalog::default();
        for model in page.data {
            catalog.insert("anthropic", "https://api.anthropic.com/v1", model);
        }
        assert_eq!(catalog.names["available"], "Claude");
        assert_eq!(catalog.names["legacy"], "legacy");
        assert!(!catalog.efforts.contains_key("legacy"));
        let effort = &catalog.efforts["available"];
        assert!(effort.adaptive_thinking);
        assert_eq!(effort.options, ["low"]);
        assert!(matches!(effort.resolve("default"), Ok(None)));
        assert!(effort.resolve("max").is_err());
    }
}
