mod oidc;

use crate::{App, Error, Result, auth, config};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::aead::{OsRng, rand_core::RngCore};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const BASE: &str = "https://api.openai.com/v1";
pub const CALLBACK_PATH: &str = "/auth/callback";
const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const DYNAMIC_CLIENT: &str = "dynamic_agent_client";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const COOKIE: &str = "ackchat_chatgpt";
const TIMEOUT: Duration = Duration::from_secs(10);

pub fn callback_url() -> std::result::Result<Url, Box<dyn std::error::Error>> {
    let port = std::env::var("CHATGPT_LOOPBACK_PORT")
        .unwrap_or_else(|_| "8080".into())
        .parse::<u16>()
        .ok()
        .filter(|&port| port != 0)
        .ok_or("CHATGPT_LOOPBACK_PORT に有効なポートを指定してください")?;
    Ok(Url::parse(&format!(
        "http://127.0.0.1:{port}{CALLBACK_PATH}"
    ))?)
}

fn random_value() -> String {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn provider_error() -> Error {
    Error(StatusCode::BAD_GATEWAY, "ChatGPT との接続に失敗しました")
}

fn signin_required() -> Error {
    Error(StatusCode::BAD_GATEWAY, "ChatGPT への再ログインが必要です")
}

#[derive(sqlx::FromRow)]
struct Registration {
    client_id: String,
    subject: String,
    email: Option<String>,
    revision: Uuid,
    credentials: Option<Vec<u8>>,
    status: String,
}

impl Registration {
    fn tokens(&self, app: &App) -> Option<Credentials> {
        serde_json::from_str(&config::unseal(app, self.credentials.as_deref()?)?).ok()
    }
}

async fn registration(db: &mut PgConnection, id: Uuid, lock: bool) -> Result<Registration> {
    let query = "SELECT client_id, subject, email, revision, credentials, status
                 FROM chatgpt_registrations WHERE connection_id = $1";
    let locking_query;
    let query = if lock {
        locking_query = format!("{query} FOR NO KEY UPDATE");
        &locking_query
    } else {
        query
    };
    sqlx::query_as(query)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(Error::missing)
}

#[derive(Deserialize, Serialize)]
struct Credentials {
    access_token: String,
    refresh_token: Option<String>,
    id_token: String,
    scope: String,
    expires_at: u64,
}

impl Credentials {
    fn status(&self) -> &'static str {
        if self
            .scope
            .split_ascii_whitespace()
            .any(|scope| scope == PLAN_SCOPE)
        {
            "connected"
        } else {
            "no_plan"
        }
    }

    fn seal(&self, app: &App) -> Result<Vec<u8>> {
        let encoded = serde_json::to_string(self).map_err(|_| provider_error())?;
        config::seal(app, &encoded)
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    token_type: String,
    expires_in: u64,
    refresh_token: Option<String>,
    id_token: Option<String>,
    scope: Option<String>,
}

impl TokenResponse {
    fn credentials(self, id_token: String, scope: String) -> Option<Credentials> {
        let valid_token =
            |token: &str| !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic());
        if !self.token_type.eq_ignore_ascii_case("bearer")
            || self.expires_in == 0
            || !valid_token(&self.access_token)
            || self
                .refresh_token
                .as_deref()
                .is_some_and(|token| !valid_token(token))
        {
            return None;
        }
        Some(Credentials {
            access_token: self.access_token,
            refresh_token: self.refresh_token,
            id_token,
            scope: self.scope.unwrap_or(scope),
            expires_at: now().checked_add(self.expires_in)?,
        })
    }
}

enum TokenError {
    InvalidGrant,
    Request,
}

async fn exchange(
    app: &App,
    form: &[(&str, &str)],
) -> std::result::Result<TokenResponse, TokenError> {
    let response = app
        .http
        .post(TOKEN)
        .timeout(TIMEOUT)
        .form(form)
        .send()
        .await
        .map_err(|_| TokenError::Request)?;
    if response.status().is_success() {
        return response.json().await.map_err(|_| TokenError::Request);
    }
    if response.status().is_client_error()
        && response.json::<Value>().await.is_ok_and(|body| {
            matches!(
                body["error"].as_str(),
                Some(
                    "invalid_grant"
                        | "invalid_refresh_token"
                        | "token_expired"
                        | "refresh_token_expired"
                        | "refresh_token_invalidated"
                        | "refresh_token_reused"
                )
            )
        })
    {
        return Err(TokenError::InvalidGrant);
    }
    Err(TokenError::Request)
}

#[derive(Deserialize)]
pub struct AuthorizeInput {
    connection_id: Option<Uuid>,
}

struct Proof {
    state: String,
    nonce: String,
    verifier: String,
}

impl Proof {
    fn new() -> Self {
        Self {
            state: random_value(),
            nonce: random_value(),
            verifier: random_value(),
        }
    }
}

enum Client<'a> {
    New,
    Registered(&'a Registration),
    Retry(&'a str),
}

impl Client<'_> {
    fn id(&self) -> &str {
        match self {
            Self::New => DYNAMIC_CLIENT,
            Self::Registered(item) => &item.client_id,
            Self::Retry(id) => id,
        }
    }
}

fn authorization_url(app: &App, host_id: Uuid, proof: &Proof, client: Client<'_>) -> Url {
    let mut url = Url::parse(AUTHORIZE).unwrap();
    let mut params = url.query_pairs_mut();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&proof.verifier));
    params.extend_pairs([
        ("response_type", "code"),
        ("client_id", client.id()),
        ("ext_agent_host_id", &host_id.urn().to_string()),
        ("redirect_uri", app.chatgpt_callback.as_str()),
        ("resource", BASE),
        ("scope", SCOPES),
        ("state", &proof.state),
        ("nonce", &proof.nonce),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    if let Client::Registered(existing) = client {
        if let Some(hints) = existing.tokens(app) {
            params.append_pair("id_token_hint", &hints.id_token);
        }
        if let Some(email) = &existing.email {
            params.append_pair("login_hint", email);
        }
        if existing.status == "no_plan" {
            params.append_pair("prompt", "consent");
        }
    } else if matches!(client, Client::New) {
        params.append_pair("agent_name_hint", "AckChat");
    }
    drop(params);
    url
}

pub async fn authorize(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<AuthorizeInput>,
) -> Result<impl IntoResponse> {
    let origin = app.chatgpt_callback.origin().ascii_serialization();
    if headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        != Some(&origin)
    {
        return Err(Error::bad(
            "ChatGPT に接続するには AckChat を 127.0.0.1 の HTTP URL で開いてください",
        ));
    }
    let login = auth::token_hash(&headers)
        .ok_or(Error(StatusCode::UNAUTHORIZED, "ログインしてください"))?;
    let proof = Proof::new();
    let browser = random_value();
    let mut tx = app.db.begin().await?;
    let existing = match input.connection_id {
        Some(id) => Some(registration(&mut tx, id, false).await?),
        None => None,
    };
    sqlx::query("INSERT INTO chatgpt_host (host_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(Uuid::new_v4())
        .execute(&mut *tx)
        .await?;
    let host_id: Uuid = sqlx::query_scalar("SELECT host_id FROM chatgpt_host")
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM chatgpt_attempts WHERE expires_at <= now()")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO chatgpt_attempts (state, login_hash, browser_hash, nonce, verifier, connection_id, revision)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (login_hash) DO UPDATE SET state = EXCLUDED.state, browser_hash = EXCLUDED.browser_hash,
             nonce = EXCLUDED.nonce, verifier = EXCLUDED.verifier, connection_id = EXCLUDED.connection_id,
             revision = EXCLUDED.revision, expires_at = EXCLUDED.expires_at, retry_client_id = NULL",
    )
    .bind(&proof.state).bind(login).bind(Sha256::digest(&browser).as_slice()).bind(&proof.nonce).bind(&proof.verifier)
    .bind(input.connection_id).bind(existing.as_ref().map(|item| item.revision))
    .execute(&mut *tx).await?;
    tx.commit().await?;
    let client = existing.as_ref().map_or(Client::New, Client::Registered);
    let url = authorization_url(&app, host_id, &proof, client);
    // A separate Lax cookie binds the top-level callback without relaxing the login cookie.
    let cookie =
        format!("{COOKIE}={browser}; Path={CALLBACK_PATH}; HttpOnly; SameSite=Lax; Max-Age=600");
    Ok((
        [(header::SET_COOKIE, cookie)],
        Json(json!({ "url": url.as_str() })),
    ))
}

#[derive(Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
    client_id: Option<String>,
    error: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Attempt {
    login_hash: Vec<u8>,
    nonce: String,
    verifier: String,
    connection_id: Option<Uuid>,
    revision: Option<Uuid>,
    retry_client_id: Option<String>,
}

pub async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    query: std::result::Result<Query<Callback>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let redirect = match query {
        Ok(Query(query)) => finish(&app, &headers, query)
            .await
            .unwrap_or_else(|_| settings_redirect("failed")),
        Err(_) => settings_redirect("failed"),
    };
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        redirect,
    )
        .into_response()
}

fn settings_redirect(status: &str) -> Redirect {
    Redirect::to(&format!("/settings/model-provider?chatgpt={status}"))
}

fn callback_client<'a>(received: Option<&'a str>, expected: Option<&'a str>) -> Option<&'a str> {
    match expected {
        Some(expected) => received.is_none_or(|id| id == expected).then_some(expected),
        None => received.filter(|id| {
            !id.is_empty()
                && id.len() <= 255
                && *id != DYNAMIC_CLIENT
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        }),
    }
}

async fn finish(app: &App, headers: &HeaderMap, callback: Callback) -> Result<Redirect> {
    let invalid = || Error::bad("ChatGPT の認証を確認できません");
    let origin = app.chatgpt_callback.origin().ascii_serialization();
    if headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        != origin.strip_prefix("http://")
    {
        return Err(invalid());
    }
    let state = callback
        .state
        .filter(|value| value.len() == 43)
        .ok_or_else(invalid)?;
    let browser = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|value| value.trim().strip_prefix("ackchat_chatgpt="))
        .filter(|value| value.len() == 43)
        .ok_or_else(invalid)?;
    let attempt: Attempt = sqlx::query_as(
        "DELETE FROM chatgpt_attempts a USING logins l
         WHERE a.state = $1 AND a.browser_hash = $2 AND a.expires_at > now()
           AND l.token_hash = a.login_hash AND l.expires_at > now()
         RETURNING a.login_hash, a.nonce, a.verifier, a.connection_id, a.revision, a.retry_client_id",
    )
    .bind(state).bind(Sha256::digest(browser).as_slice())
    .fetch_optional(&app.db).await?.ok_or_else(invalid)?;
    if let Some(error) = callback.error {
        return Ok(settings_redirect(if error == "access_denied" {
            "denied"
        } else {
            "failed"
        }));
    }
    let code = callback
        .code
        .filter(|code| !code.is_empty())
        .ok_or_else(invalid)?;
    let mut tx = app.db.begin().await?;
    let existing = if let Some(id) = attempt.connection_id {
        // Cache updates, sign-out and reauthorization all acquire these rows in this order.
        lock_connection(&mut tx, id).await?;
        let existing = registration(&mut tx, id, true).await?;
        if Some(existing.revision) != attempt.revision {
            return Err(invalid());
        }
        Some(existing)
    } else {
        None
    };
    let expected_client = existing
        .as_ref()
        .map(|item| item.client_id.as_str())
        .or(attempt.retry_client_id.as_deref());
    let client_id =
        callback_client(callback.client_id.as_deref(), expected_client).ok_or_else(invalid)?;
    let tokens = match exchange(
        app,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code", &code),
            ("code_verifier", &attempt.verifier),
            ("redirect_uri", app.chatgpt_callback.as_str()),
            ("resource", BASE),
        ],
    )
    .await
    {
        Ok(tokens) => tokens,
        Err(TokenError::InvalidGrant) if expected_client.is_none() => {
            // The initial registration already issued a client. Retry it once with a fresh proof.
            let proof = Proof::new();
            let inserted = sqlx::query(
                "INSERT INTO chatgpt_attempts (state, login_hash, browser_hash, nonce, verifier, retry_client_id)
                 SELECT $1, token_hash, $2, $3, $4, $5 FROM logins WHERE token_hash = $6 AND expires_at > now()
                 ON CONFLICT (login_hash) DO NOTHING",
            )
            .bind(&proof.state).bind(Sha256::digest(browser).as_slice()).bind(&proof.nonce)
            .bind(&proof.verifier).bind(client_id).bind(&attempt.login_hash)
            .execute(&mut *tx).await?.rows_affected() == 1;
            if !inserted {
                return Ok(settings_redirect("retry"));
            }
            let host_id = sqlx::query_scalar("SELECT host_id FROM chatgpt_host")
                .fetch_one(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(Redirect::to(
                authorization_url(app, host_id, &proof, Client::Retry(client_id)).as_str(),
            ));
        }
        Err(TokenError::InvalidGrant) => return Ok(settings_redirect("retry")),
        Err(TokenError::Request) => return Err(provider_error()),
    };
    let id_token = tokens.id_token.clone().ok_or_else(invalid)?;
    let identity = oidc::verify(app, &id_token, client_id, &attempt.nonce).await?;
    if existing
        .as_ref()
        .is_some_and(|item| item.subject != identity.sub)
    {
        return Ok(settings_redirect("different_account"));
    }
    let credentials = tokens
        .credentials(id_token, String::new())
        .ok_or_else(invalid)?;
    let status = credentials.status();
    let active_login: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT token_hash FROM logins WHERE token_hash = $1 AND expires_at > now() FOR SHARE",
    )
    .bind(attempt.login_hash)
    .fetch_optional(&mut *tx)
    .await?;
    if active_login.is_none() {
        return Err(invalid());
    }
    let revision = Uuid::new_v4();
    let encrypted = credentials.seal(app)?;
    if let Some(id) = attempt.connection_id {
        sqlx::query(
            "UPDATE chatgpt_registrations SET email = $2, revision = $3, credentials = $4, status = $5
             WHERE connection_id = $1",
        )
        .bind(id).bind(identity.email).bind(revision).bind(encrypted).bind(status)
        .execute(&mut *tx).await?;
        sqlx::query("UPDATE connections SET models_expires_at = NULL WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    } else {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO connections (id, kind, base, secret, models) VALUES ($1, 'openai_oauth', $2, '', '{}')")
            .bind(id).bind(BASE).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO chatgpt_registrations (connection_id, client_id, subject, email, revision, credentials, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        ).bind(id).bind(client_id).bind(identity.sub).bind(identity.email).bind(revision).bind(encrypted).bind(status)
            .execute(&mut *tx).await?;
    }
    let welcome = status == "connected"
        && sqlx::query(
            "UPDATE chatgpt_host SET plan_welcome_shown = true WHERE NOT plan_welcome_shown",
        )
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
    tx.commit().await?;
    Ok(settings_redirect(if welcome { "welcome" } else { status }))
}

async fn lock_connection(db: &mut PgConnection, id: Uuid) -> Result<()> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM connections WHERE id = $1 AND kind = 'openai_oauth' FOR NO KEY UPDATE",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(Error::missing)?;
    Ok(())
}

pub async fn cached_token(app: &App, db: &mut PgConnection, id: Uuid) -> Result<String> {
    let item = registration(db, id, false).await?;
    let tokens = item.tokens(app).ok_or_else(signin_required)?;
    if item.status != "connected" || tokens.expires_at <= now() {
        return Err(signin_required());
    }
    Ok(tokens.access_token)
}

pub async fn access_token(app: &App, id: Uuid) -> Result<String> {
    // A stopped chat must not cancel the persistence of a rotated refresh token.
    let app = app.clone();
    tokio::spawn(async move { renew_if_needed(&app, id).await })
        .await
        .map_err(|_| provider_error())?
}

async fn renew_if_needed(app: &App, id: Uuid) -> Result<String> {
    let mut tx = app.db.begin().await?;
    let item = registration(&mut tx, id, true).await?;
    if item.status != "connected" {
        return Err(signin_required());
    }
    let tokens = item.tokens(app).ok_or_else(signin_required)?;
    if tokens.expires_at > now().saturating_add(60)
        || (tokens.refresh_token.is_none() && tokens.expires_at > now())
    {
        return Ok(tokens.access_token);
    }
    let replacement = match tokens.refresh_token.as_deref() {
        Some(refresh_token) => {
            exchange(
                app,
                &[
                    ("grant_type", "refresh_token"),
                    ("client_id", &item.client_id),
                    ("refresh_token", refresh_token),
                    ("resource", BASE),
                ],
            )
            .await
        }
        None => Err(TokenError::InvalidGrant),
    };
    let replacement = match replacement {
        Ok(replacement) => replacement,
        Err(TokenError::Request) => return Err(provider_error()),
        Err(TokenError::InvalidGrant) => {
            clear_tokens(&mut tx, id, "reauth", item.revision).await?;
            tx.commit().await?;
            return Err(signin_required());
        }
    };
    // Keep the original verified ID token as the hint; the refresh grant rotates the renewable session.
    let updated = replacement
        .credentials(tokens.id_token, tokens.scope)
        .ok_or_else(provider_error)?;
    let status = updated.status();
    sqlx::query(
        "UPDATE chatgpt_registrations SET credentials = $2, status = $3 WHERE connection_id = $1",
    )
    .bind(id)
    .bind(updated.seal(app)?)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if status != "connected" {
        return Err(Error(
            StatusCode::BAD_GATEWAY,
            "ChatGPT プランの利用が許可されていません",
        ));
    }
    Ok(updated.access_token)
}

async fn clear_tokens(db: &mut PgConnection, id: Uuid, status: &str, revision: Uuid) -> Result<()> {
    sqlx::query("UPDATE chatgpt_registrations SET credentials = NULL, status = $2, revision = $3 WHERE connection_id = $1")
        .bind(id).bind(status).bind(revision).execute(db).await?;
    Ok(())
}

pub async fn reject_token(
    app: &App,
    db: &mut PgConnection,
    id: Uuid,
    rejected: &str,
) -> Result<()> {
    let item = registration(db, id, true).await?;
    if item
        .tokens(app)
        .is_some_and(|tokens| tokens.access_token == rejected)
    {
        sqlx::query("UPDATE chatgpt_registrations SET status = 'reauth' WHERE connection_id = $1")
            .bind(id)
            .execute(db)
            .await?;
    }
    Ok(())
}

async fn revoke(app: &App, client_id: &str, refresh_token: &str) -> bool {
    let discovery = async {
        let response = app
            .http
            .get(format!("{ISSUER}/.well-known/openid-configuration"))
            .timeout(TIMEOUT)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let doc: Value = response.json().await.ok()?;
        let endpoint = Url::parse(doc["revocation_endpoint"].as_str()?).ok()?;
        (doc["issuer"] == ISSUER
            && endpoint.origin().ascii_serialization() == ISSUER
            && endpoint.username().is_empty()
            && endpoint.password().is_none())
        .then_some(endpoint)
    };
    let Some(endpoint) = discovery.await else {
        return false;
    };
    for attempt in 0..2 {
        let response = app
            .http
            .post(endpoint.clone())
            .timeout(TIMEOUT)
            .form(&[
                ("token", refresh_token),
                ("token_type_hint", "refresh_token"),
                ("client_id", client_id),
            ])
            .send()
            .await;
        match response {
            Ok(response) if response.status() == StatusCode::OK => return true,
            Ok(response) if !response.status().is_server_error() => return false,
            _ if attempt == 0 => tokio::time::sleep(Duration::from_secs(1)).await,
            _ => break,
        }
    }
    false
}

pub async fn sign_out(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    lock_connection(&mut tx, id).await?;
    let item = registration(&mut tx, id, true).await?;
    let tokens = item.tokens(&app);
    let revocation_confirmed = match tokens
        .as_ref()
        .and_then(|tokens| tokens.refresh_token.as_deref())
    {
        Some(token) => revoke(&app, &item.client_id, token).await,
        None => item.credentials.is_none() || tokens.is_some(),
    };
    clear_tokens(&mut tx, id, "signed_out", Uuid::new_v4()).await?;
    sqlx::query("UPDATE connections SET models_expires_at = NULL WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(
        json!({ "revocation_confirmed": revocation_confirmed }),
    ))
}
