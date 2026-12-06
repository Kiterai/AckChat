use crate::{App, Error, Result};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::sse::{Event, KeepAlive, Sse},
};
use futures_util::{Stream, stream::unfold};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use std::convert::Infallible;
use uuid::Uuid;

pub async fn list(State(app): State<App>) -> Result<Json<Value>> {
    let items: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(item) FROM (
            SELECT id, name, NULL::uuid AS group_id, true AS is_group, position, false AS title_pending, pinned
            FROM session_groups
            UNION ALL SELECT id, name, group_id, false, position, title_pending, pinned FROM sessions
         ) item ORDER BY pinned DESC, position, id",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!(items)))
}

pub async fn stream(
    State(app): State<App>,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let mut changes = app.library_changes.subscribe();
    // Refresh the list on every connection, including reconnects after missed updates.
    changes.mark_changed();
    let events = unfold(changes, |mut changes| async move {
        changes.changed().await.ok()?;
        Some((Ok(Event::default().data("changed")), changes))
    });
    Sse::new(events).keep_alive(KeepAlive::default())
}

// One ordering transaction at a time, including first sends that create a session.
pub async fn lock(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(619701)")
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn first_position(
    tx: &mut Transaction<'_, Postgres>,
    group_id: Option<Uuid>,
    pinned: bool,
) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COALESCE(min(position), 0) - 1 FROM (
            SELECT position FROM session_groups WHERE $1::uuid IS NULL AND pinned = $2
            UNION ALL SELECT position FROM sessions WHERE group_id IS NOT DISTINCT FROM $1 AND pinned = $2
         ) AS siblings",
    )
    .bind(group_id)
    .bind(pinned)
    .fetch_one(&mut **tx)
    .await?)
}

pub async fn create_group(State(app): State<App>, Json(input): Json<Name>) -> Result<StatusCode> {
    let name = checked_name(&input.name)?;
    let mut tx = app.db.begin().await?;
    lock(&mut tx).await?;
    let position = first_position(&mut tx, None, false).await?;
    sqlx::query("INSERT INTO session_groups (id, name, position) VALUES ($1, $2, $3)")
        .bind(Uuid::new_v4())
        .bind(name)
        .bind(position)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.library_changes.send_replace(());
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct Name {
    name: String,
}

fn checked_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.contains('\0') || name.chars().count() > 160 {
        return Err(Error::bad("名前は1～160文字で入力してください"));
    }
    Ok(name)
}

async fn rename(app: &App, id: Uuid, name: &str, query: &str) -> Result<StatusCode> {
    let name = checked_name(name)?;
    if sqlx::query(query)
        .bind(id)
        .bind(name)
        .execute(&app.db)
        .await?
        .rows_affected()
        == 0
    {
        return Err(Error::missing());
    }
    app.library_changes.send_replace(());
    Ok(StatusCode::NO_CONTENT)
}

pub async fn rename_group(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(input): Json<Name>,
) -> Result<StatusCode> {
    rename(
        &app,
        id,
        &input.name,
        "UPDATE session_groups SET name = $2 WHERE id = $1",
    )
    .await
}

pub async fn rename_session(
    State(app): State<App>,
    Path(id): Path<Uuid>,
    Json(input): Json<Name>,
) -> Result<StatusCode> {
    rename(
        &app,
        id,
        &input.name,
        "UPDATE sessions SET name = $2, manual_name = true, title_pending = false WHERE id = $1",
    )
    .await
}

pub async fn remove_group(State(app): State<App>, Path(id): Path<Uuid>) -> Result<StatusCode> {
    let mut tx = app.db.begin().await?;
    lock(&mut tx).await?;
    let position: i64 = sqlx::query_scalar(
        "SELECT COALESCE(max(position), 0) + 1 FROM (
            SELECT position FROM session_groups
            UNION ALL SELECT position FROM sessions WHERE group_id IS NULL
         ) AS siblings",
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "WITH moved AS (SELECT id, row_number() OVER (ORDER BY pinned DESC, position, id) AS n FROM sessions WHERE group_id = $1)
         UPDATE sessions SET group_id = NULL, pinned = false, position = $2 + moved.n - 1 FROM moved WHERE sessions.id = moved.id")
        .bind(id).bind(position).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM session_groups WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.library_changes.send_replace(());
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_session(State(app): State<App>, Path(id): Path<Uuid>) -> Result<StatusCode> {
    let mut tx = app.db.begin().await?;
    lock(&mut tx).await?;
    sqlx::query("DELETE FROM sessions WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.library_changes.send_replace(());
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Pin {
    id: Uuid,
    pinned: bool,
}

pub async fn pin(State(app): State<App>, Json(input): Json<Pin>) -> Result<StatusCode> {
    let mut tx = app.db.begin().await?;
    lock(&mut tx).await?;
    let (is_group, group_id, pinned): (bool, Option<Uuid>, bool) = sqlx::query_as(
        "SELECT true, NULL::uuid, pinned FROM session_groups WHERE id = $1
         UNION ALL SELECT false, group_id, pinned FROM sessions WHERE id = $1",
    )
    .bind(input.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Error::missing)?;
    if pinned != input.pinned {
        let position = first_position(&mut tx, group_id, input.pinned).await?;
        let table = if is_group {
            "session_groups"
        } else {
            "sessions"
        };
        sqlx::query(&format!(
            "UPDATE {table} SET pinned = $2, position = $3 WHERE id = $1"
        ))
        .bind(input.id)
        .bind(input.pinned)
        .bind(position)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if pinned != input.pinned {
        app.library_changes.send_replace(());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Move {
    id: Uuid,
    group_id: Option<Uuid>,
    before: Option<Uuid>,
}

pub async fn reorder(State(app): State<App>, Json(input): Json<Move>) -> Result<StatusCode> {
    let mut tx = app.db.begin().await?;
    lock(&mut tx).await?;
    let is_group: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM session_groups WHERE id = $1)")
            .bind(input.id)
            .fetch_one(&mut *tx)
            .await?;
    if let Some(group) = input.group_id
        && (is_group
            || !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM session_groups WHERE id = $1)",
            )
            .bind(group)
            .fetch_one(&mut *tx)
            .await?)
    {
        return Err(Error::bad("移動先が無効です"));
    }
    if input.before == Some(input.id) {
        return Err(Error::bad("移動先が無効です"));
    }
    if !is_group
        && sqlx::query(
            "UPDATE sessions SET group_id = $2,
             pinned = pinned AND (group_id IS NULL OR group_id IS NOT DISTINCT FROM $2)
             WHERE id = $1",
        )
        .bind(input.id)
        .bind(input.group_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 0
    {
        return Err(Error::missing());
    }
    let mut ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM (
                SELECT id, position, pinned FROM sessions WHERE group_id IS NOT DISTINCT FROM $1
                UNION ALL SELECT id, position, pinned FROM session_groups WHERE $1::uuid IS NULL
             ) items WHERE id <> $2 ORDER BY pinned DESC, position, id",
    )
    .bind(input.group_id)
    .bind(input.id)
    .fetch_all(&mut *tx)
    .await?;
    let index = match input.before {
        Some(before) => ids
            .iter()
            .position(|id| *id == before)
            .ok_or(Error::bad("移動先が無効です"))?,
        None => ids.len(),
    };
    ids.insert(index, input.id);
    for table in ["sessions", "session_groups"] {
        sqlx::query(&format!(
                "UPDATE {table} SET position = ordering.n FROM unnest($1::uuid[]) WITH ORDINALITY ordering(id, n)
                 WHERE {table}.id = ordering.id"))
                .bind(&ids).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    app.library_changes.send_replace(());
    Ok(StatusCode::NO_CONTENT)
}
