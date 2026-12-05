use crate::{
    App, Error, Result,
    config::{self, Agent, Connection},
    library,
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Deserialize)]
pub struct Send {
    id: Uuid,
    session_id: Option<Uuid>,
    group_id: Option<Uuid>,
    parent_id: Option<Uuid>,
    prompt: String,
    agent_id: Uuid,
    connection_id: Uuid,
    model: String,
    effort: String,
    access: String,
}

pub async fn history(State(app): State<App>, Path(id): Path<Uuid>) -> Result<Json<Value>> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    let name: String = sqlx::query_scalar("SELECT name FROM sessions WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(Error::missing)?;
    let turns: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(t) - 'created_at' FROM turns t WHERE session_id = $1 ORDER BY ordinal",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "name": name, "turns": turns })))
}

pub async fn send(State(app): State<App>, Json(input): Json<Send>) -> Result<Json<Value>> {
    if input.prompt.trim().is_empty()
        || input.prompt.chars().count() > 32000
        || input.prompt.contains('\0')
        || input.access != "none"
    {
        return Err(Error::bad(
            "入力内容と過去のセッションへのアクセス設定を確認してください",
        ));
    }
    let refresh = config::refresh_models(&app, input.connection_id).await;
    let mut tx = app.db.begin().await?;
    library::lock(&mut tx).await?;
    if let Some(session_id) =
        sqlx::query_scalar::<_, Uuid>("SELECT session_id FROM turns WHERE id = $1")
            .bind(input.id)
            .fetch_optional(&mut *tx)
            .await?
    {
        return Ok(Json(
            json!({ "session_id": session_id, "turn_id": input.id }),
        ));
    }
    refresh?;
    let agent: Agent =
        sqlx::query_as("SELECT name, backend, system_prompt FROM agents WHERE id = $1")
            .bind(input.agent_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(Error::missing)?;
    let connection: Connection = sqlx::query_as(
        "SELECT kind, base, secret, model_efforts,
                CASE WHEN models_expires_at > now() THEN models ELSE ARRAY[]::text[] END AS models
             FROM connections WHERE id = $1",
    )
    .bind(input.connection_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Error::missing)?;
    if agent.backend != "api"
        || !connection.allowed(&app)
        || !connection.models.contains(&input.model)
    {
        return Err(Error::bad(
            "このエージェントとモデルの組み合わせは利用できません",
        ));
    }
    let effort = connection
        .model_efforts
        .get(&input.model)
        .unwrap_or(&config::ModelEffort::default())
        .resolve(&input.effort)?
        .map(str::to_owned);
    let key = config::unseal(&app, &connection.secret).ok_or(Error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "接続情報を復号できません",
    ))?;
    let is_first = input.session_id.is_none();
    let session_id = match input.session_id {
        Some(id) => {
            if !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM sessions WHERE id = $1)",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
            {
                return Err(Error::missing());
            }
            if sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM turns WHERE session_id = $1 AND state = 'running')",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
            {
                return Err(Error(StatusCode::CONFLICT, "回答を生成中です"));
            }
            id
        }
        None if input.parent_id.is_none() => {
            if let Some(group_id) = input.group_id
                && !sqlx::query_scalar::<_, bool>(
                    "SELECT EXISTS (SELECT 1 FROM session_groups WHERE id = $1)",
                )
                .bind(group_id)
                .fetch_one(&mut *tx)
                .await?
            {
                return Err(Error::bad("所属フォルダが見つかりません"));
            }
            let id = Uuid::new_v4();
            let name: String = input
                .prompt
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(80)
                .collect();
            let position = library::next_position(&mut tx, input.group_id).await?;
            sqlx::query(
                "INSERT INTO sessions (id, group_id, name, position, title_pending)
                 VALUES ($1, $2, $3, $4, true)",
            )
            .bind(id)
            .bind(input.group_id)
            .bind(name)
            .bind(position)
            .execute(&mut *tx)
            .await?;
            id
        }
        None => return Err(Error::bad("分岐元が無効です")),
    };
    let path: Vec<(String, String)> = if let Some(parent) = input.parent_id {
        let rows = sqlx::query_as(
            "WITH RECURSIVE path AS (
                SELECT id, parent_id, ordinal, prompt, answer FROM turns WHERE session_id = $1 AND id = $2
                UNION ALL
                SELECT t.id, t.parent_id, t.ordinal, t.prompt, t.answer FROM turns t JOIN path p ON t.id = p.parent_id
             ) SELECT prompt, answer FROM path ORDER BY ordinal")
            .bind(session_id).bind(parent).fetch_all(&mut *tx).await?;
        if rows.is_empty() {
            return Err(Error::bad("分岐元が無効です"));
        }
        rows
    } else {
        Vec::new()
    };
    let snapshot = json!({
        "id": input.agent_id, "name": agent.name, "backend": agent.backend, "system_prompt": agent.system_prompt
    });
    sqlx::query(
        "INSERT INTO turns (id, session_id, parent_id, prompt, state, agent, connection_id, model, effort)
         VALUES ($1, $2, $3, $4, 'running', $5, $6, $7, $8)")
        .bind(input.id).bind(session_id).bind(input.parent_id).bind(&input.prompt).bind(snapshot)
        .bind(input.connection_id).bind(&input.model).bind(&input.effort).execute(&mut *tx).await?;
    tx.commit().await?;

    let mut messages = Vec::new();
    for (prompt, answer) in path {
        messages.push(json!({ "role": "user", "content": prompt }));
        if !answer.is_empty() {
            messages.push(json!({ "role": "assistant", "content": answer }));
        }
    }
    messages.push(json!({ "role": "user", "content": input.prompt }));
    let provider = Provider {
        app,
        connection,
        key,
        model: input.model,
    };
    tokio::spawn(async move {
        let start = Instant::now();
        let result = provider
            .generate(
                messages,
                &agent.system_prompt,
                effort.as_deref(),
                Some(input.id),
            )
            .await;
        let error = result.as_ref().err().map(String::as_str);
        if let Err(error) =
            sqlx::query("UPDATE turns SET state = $2, error = $3, elapsed_ms = $4 WHERE id = $1")
                .bind(input.id)
                .bind(if error.is_none() { "done" } else { "error" })
                .bind(error)
                .bind(start.elapsed().as_millis() as i64)
                .execute(&provider.app.db)
                .await
        {
            eprintln!("turn completion: {error}");
        }
        if is_first {
            let title = if result.is_ok() {
                tokio::time::timeout(Duration::from_secs(20), provider.title(&input.prompt))
                    .await
                    .ok()
                    .flatten()
            } else {
                None
            };
            if let Err(error) = sqlx::query(
                "UPDATE sessions SET name = COALESCE($2, name), title_pending = false
                 WHERE id = $1 AND title_pending AND NOT manual_name",
            )
            .bind(session_id)
            .bind(title)
            .execute(&provider.app.db)
            .await
            {
                eprintln!("session title: {error}");
            }
        }
    });
    Ok(Json(
        json!({ "session_id": session_id, "turn_id": input.id }),
    ))
}

struct Provider {
    app: App,
    connection: Connection,
    key: String,
    model: String,
}

impl Provider {
    async fn generate(
        &self,
        messages: Vec<Value>,
        instructions: &str,
        effort: Option<&str>,
        turn: Option<Uuid>,
    ) -> std::result::Result<String, String> {
        let base = self.connection.base.trim_end_matches('/');
        let request = if self.connection.kind == "anthropic" {
            let mut body = json!({
                "model": self.model, "stream": true, "messages": messages,
                "max_tokens": if turn.is_some() { 8192 } else { 128 }
            });
            if !instructions.is_empty() {
                body["system"] = json!(instructions);
            }
            if let Some(effort) = effort {
                body["output_config"] = json!({ "effort": effort });
                if self
                    .connection
                    .model_efforts
                    .get(&self.model)
                    .is_some_and(|model| model.adaptive_thinking)
                {
                    body["thinking"] = json!({ "type": "adaptive" });
                }
            }
            self.app
                .http
                .post(format!("{base}/messages"))
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", &self.key)
                .json(&body)
        } else {
            let mut body =
                json!({ "model": self.model, "stream": true, "store": false, "input": messages });
            if !instructions.is_empty() {
                body["instructions"] = json!(instructions);
            }
            if turn.is_none() {
                body["max_output_tokens"] = json!(256);
            }
            if let Some(effort) = effort {
                body["reasoning"] = json!({ "effort": effort });
            }
            self.app
                .http
                .post(format!("{base}/responses"))
                .bearer_auth(&self.key)
                .json(&body)
        };
        let mut response = request
            .send()
            .await
            .map_err(|_| "モデルの接続先に到達できません")?;
        if !response.status().is_success() {
            return Err(format!(
                "モデルの接続先がエラーを返しました (HTTP {})",
                response.status().as_u16()
            ));
        }
        let mut output = String::new();
        let mut pending = Vec::new();
        let mut event = String::new();
        let mut last_save = Instant::now() - Duration::from_secs(1);
        let mut saved_len = 0;
        let mut finished = false;
        let mut failure = None;
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => {
                    failure = Some("回答の受信が中断しました");
                    break;
                }
            };
            pending.extend_from_slice(&chunk);
            let mut consumed = 0;
            while let Some(end) = pending[consumed..].iter().position(|&byte| byte == b'\n') {
                let line = &pending[consumed..consumed + end];
                consumed += end + 1;
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                if line.is_empty() {
                    if let Ok(value) = serde_json::from_str::<Value>(&event) {
                        match value["type"].as_str().unwrap_or_default() {
                            "response.output_text.delta" | "response.refusal.delta" => {
                                output.push_str(value["delta"].as_str().unwrap_or_default());
                            }
                            "content_block_delta" if value["delta"]["type"] == "text_delta" => {
                                output
                                    .push_str(value["delta"]["text"].as_str().unwrap_or_default());
                            }
                            "content_block_start" if value["content_block"]["type"] == "text" => {
                                output.push_str(
                                    value["content_block"]["text"].as_str().unwrap_or_default(),
                                );
                            }
                            "response.completed" | "message_stop" => finished = true,
                            "response.failed" | "response.incomplete" | "error" => {
                                failure = Some("モデルが回答を完了できませんでした");
                            }
                            _ => {}
                        }
                    }
                    event.clear();
                } else if let Some(data) = line.strip_prefix(b"data:") {
                    if !event.is_empty() {
                        event.push('\n');
                    }
                    event.push_str(&String::from_utf8_lossy(
                        data.strip_prefix(b" ").unwrap_or(data),
                    ));
                }
            }
            pending.drain(..consumed);
            if output.len() > 2 * 1024 * 1024 || pending.len() + event.len() > 4 * 1024 * 1024 {
                failure = Some("回答が保存可能なサイズを超えました");
                break;
            }
            if let Some(id) = turn
                && output.len() != saved_len
                && last_save.elapsed() >= Duration::from_millis(150)
            {
                self.save(id, &output).await?;
                last_save = Instant::now();
                saved_len = output.len();
            }
            if finished || failure.is_some() {
                break;
            }
        }
        if let Some(id) = turn
            && output.len() != saved_len
            && output.len() <= 2 * 1024 * 1024
        {
            self.save(id, &output).await?;
        }
        if let Some(message) = failure {
            return Err(message.into());
        }
        if !finished {
            return Err("回答の完了イベントを受信できませんでした".into());
        }
        Ok(output)
    }

    async fn save(&self, id: Uuid, answer: &str) -> std::result::Result<(), String> {
        let updated = sqlx::query("UPDATE turns SET answer = $2 WHERE id = $1")
            .bind(id)
            .bind(answer.replace('\0', ""))
            .execute(&self.app.db)
            .await
            .map_err(|_| "回答を保存できません")?;
        if updated.rows_affected() == 0 {
            return Err("セッションが削除されました".into());
        }
        Ok(())
    }

    async fn title(&self, prompt: &str) -> Option<String> {
        let prompt: String = prompt.chars().take(2000).collect();
        let generated = self
            .generate(
                vec![json!({ "role": "user", "content": prompt })],
                "次の会話の短いタイトルを、本文と同じ言語で1行だけ返してください。",
                None,
                None,
            )
            .await
            .ok()?;
        let title: String = generated
            .trim()
            .lines()
            .next()?
            .replace('\0', "")
            .chars()
            .take(80)
            .collect();
        (!title.is_empty()).then_some(title)
    }
}

pub async fn stream(
    State(app): State<App>,
    Path(id): Path<Uuid>,
) -> Result<Sse<impl futures_util::Stream<Item = std::result::Result<Event, Infallible>>>> {
    let state = futures_util::stream::unfold(
        (app, None, false),
        move |(app, mut previous, mut done)| async move {
            if done {
                return None;
            }
            loop {
                let result: std::result::Result<Option<Value>, _> = sqlx::query_scalar(
                "SELECT jsonb_build_object('answer', answer, 'state', state, 'error', error, 'elapsed_ms', elapsed_ms)
                 FROM turns WHERE id = $1")
                .bind(id).fetch_optional(&app.db).await;
                let value = match result {
                    Ok(Some(value)) => value,
                    Ok(None) => json!({ "state": "error", "error": "対象が見つかりません" }),
                    Err(_) => json!({ "state": "error", "error": "回答の進捗を取得できません" }),
                };
                if previous.as_ref() != Some(&value) {
                    done = value["state"] != "running";
                    let event = Event::default().data(value.to_string());
                    previous = Some(value);
                    return Some((Ok(event), (app, previous, done)));
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        },
    );
    Ok(Sse::new(state).keep_alive(KeepAlive::default()))
}
