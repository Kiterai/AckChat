mod auth;
mod chat;
mod chatgpt;
mod config;
mod data;
mod diagrams;
mod library;
mod search;
mod vector_search;
mod web_search;
mod workspace;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use chacha20poly1305::XChaCha20Poly1305;
use serde_json::json;
use sqlx::PgPool;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Notify, watch};
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

#[derive(Clone)]
struct App(Arc<Services>);

struct Services {
    db: PgPool,
    http: reqwest::Client,
    cipher: XChaCha20Poly1305,
    secure_cookie: bool,
    chatgpt_callback: reqwest::Url,
    allowed_bases: Vec<reqwest::Url>,
    password_workers: Arc<tokio::sync::Semaphore>,
    embeddings: Option<vector_search::Embeddings>,
    active_turns: Mutex<HashMap<Uuid, Arc<Notify>>>,
    library_changes: watch::Sender<()>,
    workspaces: workspace::Workspaces,
    tool_call_limits: chat::ToolCallLimits,
}

impl std::ops::Deref for App {
    type Target = Services;
    fn deref(&self) -> &Services {
        &self.0
    }
}

struct Error(StatusCode, &'static str);
type Result<T> = std::result::Result<T, Error>;

impl Error {
    fn bad(message: &'static str) -> Self {
        Self(StatusCode::BAD_REQUEST, message)
    }

    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "対象が見つかりません")
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        eprintln!("database: {error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "データベースの処理に失敗しました",
        )
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

async fn same_origin(request: Request, next: Next) -> Response {
    // JSON writes cannot be submitted by a cross-origin HTML form; no CORS is enabled.
    if !request.method().is_safe()
        && request
            .headers()
            .get("x-ackchat")
            .and_then(|value| value.to_str().ok())
            != Some("1")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    response
}

async fn require_account(State(app): State<App>, request: Request, next: Next) -> Response {
    match auth::authenticated(&app, request.headers()).await {
        Ok(true) => next.run(request).await,
        Ok(false) => Error(StatusCode::UNAUTHORIZED, "ログインしてください").into_response(),
        Err(error) => error.into_response(),
    }
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let db = PgPool::connect(&std::env::var("DATABASE_URL")?).await?;
    sqlx::migrate!().run(&db).await?;
    auth::initialize(&db).await?;
    sqlx::query("UPDATE turns SET state = 'error', error = 'サーバーの再起動により中断しました' WHERE state = 'running'")
        .execute(&db).await?;
    sqlx::query("UPDATE sessions SET title_pending = false WHERE title_pending")
        .execute(&db)
        .await?;

    let allowed_bases = std::env::var("ALLOWED_API_BASES")
        .unwrap_or_else(|_| "https://api.openai.com/v1".into())
        .split(',')
        .filter(|base| !base.trim().is_empty())
        .map(|base| {
            config::parse_base(base.trim()).ok_or("ALLOWED_API_BASES に無効な URL があります")
        })
        .collect::<std::result::Result<_, _>>()?;
    let key_file = std::env::var("APP_KEY_FILE").unwrap_or_else(|_| "connection.key".into());
    let app = App(Arc::new(Services {
        db,
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(300))
            .build()?,
        cipher: config::load_cipher(&key_file)?,
        secure_cookie: std::env::var("COOKIE_SECURE").as_deref() == Ok("true"),
        chatgpt_callback: chatgpt::callback_url()?,
        allowed_bases,
        password_workers: Arc::new(tokio::sync::Semaphore::new(2)),
        embeddings: vector_search::Embeddings::from_env()?,
        active_turns: Mutex::default(),
        library_changes: watch::Sender::new(()),
        workspaces: workspace::Workspaces::from_env()?,
        tool_call_limits: chat::ToolCallLimits::from_env()?,
    }));
    if let Some(embeddings) = app.embeddings.clone() {
        tokio::spawn(embeddings.index_history(app.db.clone()));
    }
    let protected = Router::new()
        .route("/account", get(auth::account).patch(auth::update))
        .route("/logout", post(auth::logout))
        .route("/library", get(library::list))
        .route("/library/stream", get(library::stream))
        .route("/data/export", get(data::export))
        .route(
            "/data/import/{source}",
            post(data::import).layer(DefaultBodyLimit::max(data::IMPORT_LIMIT)),
        )
        .route("/groups", post(library::create_group))
        .route(
            "/groups/{id}",
            patch(library::rename_group).delete(library::remove_group),
        )
        .route(
            "/sessions/{id}",
            get(chat::history)
                .patch(library::rename_session)
                .delete(library::remove_session),
        )
        .route("/order", post(library::reorder))
        .route("/pin", post(library::pin))
        .route("/agents", get(config::settings).post(config::create_agent))
        .route(
            "/agents/{id}",
            patch(config::update_agent).delete(config::remove_agent),
        )
        .route("/connections", post(config::create_connection))
        .route("/connections/{id}", delete(config::remove_connection))
        .route("/chatgpt/authorize", post(chatgpt::authorize))
        .route("/chatgpt/{id}/sign-out", post(chatgpt::sign_out))
        .route("/web-search/{provider}", post(web_search::set_key))
        .route("/turns", post(chat::send))
        .route("/turns/{id}/stream", get(chat::stream))
        .route("/turns/{id}/stop", post(chat::stop))
        .route("/files/{id}", get(workspace::download))
        .route("/search", get(search::search))
        .route("/diagrams/plantuml", post(diagrams::plantuml))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_account));
    let api = protected
        .route("/login", post(auth::login))
        .layer(DefaultBodyLimit::max(512 * 1024))
        .layer(middleware::from_fn(same_origin));
    let web_root = std::env::var("WEB_ROOT").unwrap_or_else(|_| "web/dist".into());
    let index = ServeFile::new(std::path::Path::new(&web_root).join("index.html"));
    let router = Router::new()
        .nest("/api", api)
        .route(chatgpt::CALLBACK_PATH, get(chatgpt::callback))
        .route_service("/chat/{id}", index.clone())
        .route_service("/chat/{id}/{message}", index.clone())
        .route_service("/settings", index.clone())
        .route_service("/settings/agents", index.clone())
        .route_service("/settings/model-provider", index.clone())
        .route_service("/settings/cli-agents", index.clone())
        .route_service("/settings/web-search", index.clone())
        .route_service("/settings/data", index.clone())
        .route_service("/settings/account", index.clone())
        .fallback_service(ServeDir::new(web_root).not_found_service(index))
        .with_state(app);
    let address = std::env::var("LISTEN_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, router).await?;
    Ok(())
}
