mod formats;

use crate::{App, Error, Result, library};
use axum::{
    Json,
    extract::{Path, State, rejection::JsonRejection},
    http::{StatusCode, header},
};
use serde_json::{Value, json};
use uuid::Uuid;

pub const IMPORT_LIMIT: usize = 64 * 1024 * 1024;

pub async fn export(
    State(app): State<App>,
) -> Result<([(header::HeaderName, &'static str); 1], Json<Value>)> {
    let data: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'format', 'ackchat', 'version', 1,
            'session_groups', COALESCE((SELECT jsonb_agg(g ORDER BY pinned DESC, position, id) FROM session_groups g), '[]'),
            'sessions', COALESCE((SELECT jsonb_agg(s ORDER BY pinned DESC, position, id) FROM sessions s), '[]'),
            'turns', COALESCE((SELECT jsonb_agg(t ORDER BY ordinal) FROM turns t), '[]'),
            'agents', COALESCE((SELECT jsonb_agg(a ORDER BY created_at, id) FROM agents a), '[]'),
            'connections', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                'id', id, 'kind', kind, 'base', base, 'created_at', created_at
            ) ORDER BY created_at, id) FROM connections), '[]')
        )",
    )
    .fetch_one(&app.db)
    .await?;
    Ok((
        [(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"ackchat.json\"",
        )],
        Json(data),
    ))
}

pub async fn import(
    State(app): State<App>,
    Path(provider): Path<formats::Provider>,
    input: std::result::Result<Json<Vec<Value>>, JsonRejection>,
) -> Result<Json<Value>> {
    let Json(input) = input.map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "会話のJSONデータは64 MiB以下にしてください",
            )
        } else {
            Error::bad("会話のJSONデータの形式が無効です")
        }
    })?;
    let (conversations, unsupported) = formats::parse(provider, input)?;
    let mut tx = app.db.begin().await?;
    library::lock(&mut tx).await?;
    let mut position = library::first_position(&mut tx, None, false).await?;
    let mut imported = 0;
    let mut duplicates = 0;
    for conversation in conversations.into_iter().rev() {
        let id = Uuid::new_v4();
        let inserted = sqlx::query(
            "INSERT INTO sessions (id, name, manual_name, position, import_source, import_id)
             VALUES ($1, $2, true, $3, $4, $5)
             ON CONFLICT (import_source, import_id) DO NOTHING",
        )
        .bind(id)
        .bind(&conversation.title)
        .bind(position)
        .bind(provider.id())
        .bind(&conversation.origin)
        .execute(&mut *tx)
        .await?;
        if inserted.rows_affected() == 0 {
            duplicates += 1;
            continue;
        }
        sqlx::query(
            "INSERT INTO turns (id, session_id, parent_id, prompt, answer, state, agent, connection_id,
                                model, effort, created_at, responded_at)
             SELECT t.id, $1, t.parent_id, t.prompt, t.answer, 'done', $3, $4,
                    COALESCE(t.model, '不明'), 'default', COALESCE(dates.created_at, dates.responded_at, now()), dates.responded_at
             FROM jsonb_array_elements($2::jsonb) WITH ORDINALITY AS entry(body, n)
             CROSS JOIN LATERAL jsonb_to_record(entry.body) AS t(
                 id uuid, parent_id uuid, prompt text, answer text, model text, created_at jsonb, responded_at jsonb
             )
             CROSS JOIN LATERAL (SELECT
                 CASE jsonb_typeof(t.created_at) WHEN 'number' THEN to_timestamp(t.created_at::double precision)
                      WHEN 'string' THEN (t.created_at #>> '{}')::timestamptz END AS created_at,
                 CASE jsonb_typeof(t.responded_at) WHEN 'number' THEN to_timestamp(t.responded_at::double precision)
                      WHEN 'string' THEN (t.responded_at #>> '{}')::timestamptz END AS responded_at
             ) AS dates
             ORDER BY entry.n",
        )
        .bind(id)
        .bind(sqlx::types::Json(&conversation.turns))
        .bind(json!({ "name": provider.name(), "backend": "import" }))
        .bind(Uuid::nil())
        .execute(&mut *tx)
        .await
        .map_err(|error| match &error {
            sqlx::Error::Database(db)
                if matches!(db.code().as_deref(), Some("22007" | "22008" | "22009")) =>
            {
                Error::bad("会話に無効な日時が含まれています")
            }
            _ => error.into(),
        })?;
        position -= 1;
        imported += 1;
    }
    tx.commit().await?;
    if imported > 0 {
        app.library_changes.send_replace(());
    }
    Ok(Json(
        json!({ "imported": imported, "duplicates": duplicates, "unsupported": unsupported }),
    ))
}
