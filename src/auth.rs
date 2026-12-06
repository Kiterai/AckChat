use crate::{App, Error, Result};
use argon2::{
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
    password_hash::{SaltString, rand_core::OsRng},
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Credentials {
    email: String,
    password: String,
}

impl Credentials {
    fn valid(&self) -> bool {
        self.email.len() <= 254
            && self.email.contains('@')
            && !self.email.chars().any(char::is_whitespace)
            && (8..=1024).contains(&self.password.len())
    }
}

fn hash(password: &str) -> std::result::Result<String, argon2::password_hash::Error> {
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))?
        .to_string())
}

pub async fn initialize(db: &PgPool) -> std::result::Result<(), Box<dyn std::error::Error>> {
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM account)")
        .fetch_one(db)
        .await?
    {
        return Ok(());
    }
    let credentials = Credentials {
        email: std::env::var("USER_EMAIL")
            .unwrap_or_default()
            .trim()
            .to_owned(),
        password: std::env::var("USER_PASSWORD").unwrap_or_default(),
    };
    if credentials.email.is_empty() && credentials.password.is_empty() {
        eprintln!("初期ユーザを作成するには USER_EMAIL と USER_PASSWORD を設定してください");
        return Ok(());
    }
    if !credentials.valid() {
        return Err("USER_EMAIL と USER_PASSWORD（8 バイト以上）を確認してください".into());
    }
    sqlx::query("INSERT INTO account VALUES (1, $1, $2) ON CONFLICT DO NOTHING")
        .bind(&credentials.email)
        .bind(hash(&credentials.password)?)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) fn token_hash(headers: &HeaderMap) -> Option<Vec<u8>> {
    let token = headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|cookie| cookie.trim().strip_prefix("ackchat_session="))?;
    Some(Sha256::digest(token).to_vec())
}

pub async fn authenticated(app: &App, headers: &HeaderMap) -> Result<bool> {
    let Some(hash) = token_hash(headers) else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM logins WHERE token_hash = $1 AND expires_at > now())",
    )
    .bind(hash)
    .fetch_one(&app.db)
    .await?)
}

fn cookie(app: &App, token: &str, max_age: u32) -> HeaderMap {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::SET_COOKIE,
        format!(
            "ackchat_session={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}"
        )
        .parse()
        .unwrap(),
    );
    headers
}

pub async fn login(
    State(app): State<App>,
    Json(credentials): Json<Credentials>,
) -> Result<(HeaderMap, Json<Value>)> {
    let denied = || {
        Error(
            StatusCode::UNAUTHORIZED,
            "メールアドレスまたはパスワードが違います",
        )
    };
    if !credentials.valid() {
        return Err(denied());
    }
    let email = credentials.email;
    let Some(encoded): Option<String> =
        sqlx::query_scalar("SELECT password FROM account WHERE lower(email) = lower($1)")
            .bind(&email)
            .fetch_optional(&app.db)
            .await?
    else {
        return Err(denied());
    };
    let permit = app
        .password_workers
        .clone()
        .try_acquire_owned()
        .map_err(|_| {
            Error(
                StatusCode::TOO_MANY_REQUESTS,
                "ログイン処理が混み合っています",
            )
        })?;
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&encoded)
            .is_ok_and(|hash| {
                Argon2::default()
                    .verify_password(credentials.password.as_bytes(), &hash)
                    .is_ok()
            })
            .then_some(encoded)
    })
    .await
    .ok()
    .flatten()
    .ok_or_else(denied)?;
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let mut tx = app.db.begin().await?;
    let still_valid: Option<i32> = sqlx::query_scalar(
        "SELECT id FROM account WHERE lower(email) = lower($1) AND password = $2 FOR SHARE",
    )
    .bind(&email)
    .bind(verified)
    .fetch_optional(&mut *tx)
    .await?;
    if still_valid.is_none() {
        return Err(denied());
    }
    sqlx::query("DELETE FROM logins WHERE expires_at <= now()")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO logins (token_hash) VALUES ($1)")
        .bind(Sha256::digest(&token).to_vec())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        cookie(&app, &token, 604800),
        Json(json!({ "email": email })),
    ))
}

pub async fn logout(State(app): State<App>, headers: HeaderMap) -> Result<HeaderMap> {
    if let Some(hash) = token_hash(&headers) {
        sqlx::query("DELETE FROM logins WHERE token_hash = $1")
            .bind(hash)
            .execute(&app.db)
            .await?;
    }
    Ok(cookie(&app, "", 0))
}

pub async fn account(State(app): State<App>) -> Result<Json<Value>> {
    let email: String = sqlx::query_scalar("SELECT email FROM account")
        .fetch_one(&app.db)
        .await?;
    Ok(Json(json!({ "email": email })))
}

pub async fn update(
    State(app): State<App>,
    headers: HeaderMap,
    Json(credentials): Json<Credentials>,
) -> Result<Json<Value>> {
    let email = credentials.email.trim().to_owned();
    if credentials.password.is_empty() {
        if email.len() > 254 || !email.contains('@') || email.chars().any(char::is_whitespace) {
            return Err(Error::bad("有効なメールアドレスを入力してください"));
        }
        sqlx::query("UPDATE account SET email = $1")
            .bind(&email)
            .execute(&app.db)
            .await?;
    } else {
        if !credentials.valid() {
            return Err(Error::bad(
                "メールアドレスとパスワード（8 バイト以上）を確認してください",
            ));
        }
        let encoded = tokio::task::spawn_blocking(move || hash(&credentials.password))
            .await
            .ok()
            .and_then(std::result::Result::ok)
            .ok_or(Error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "パスワードを更新できません",
            ))?;
        let mut tx = app.db.begin().await?;
        sqlx::query("UPDATE account SET email = $1, password = $2")
            .bind(&email)
            .bind(encoded)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM logins WHERE token_hash <> $1")
            .bind(token_hash(&headers))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(Json(json!({ "email": email })))
}
