use crate::{App, Error, Result};
use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

const MAX_HITS: usize = 60;

#[derive(Clone, Copy)]
pub struct HistoryScope {
    pub session_id: Uuid,
    pub group_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct Search {
    q: String,
    mode: String,
}

#[derive(FromRow)]
struct Candidate {
    id: Uuid,
    session_id: Uuid,
    ordinal: i64,
    title: String,
    prompt: String,
    answer: String,
}

#[derive(FromRow)]
struct VectorCandidate {
    id: Uuid,
    session_id: Uuid,
    title: String,
    role: String,
    body: String,
    start_byte: i32,
}

#[derive(Serialize)]
struct Part {
    text: String,
    matched: bool,
}

#[derive(Serialize)]
pub struct Hit {
    id: Uuid,
    session_id: Uuid,
    title: String,
    role: &'static str,
    parts: Vec<Part>,
}

pub async fn search(State(app): State<App>, Query(query): Query<Search>) -> Result<Json<Vec<Hit>>> {
    if query.q.chars().count() > 256 {
        return Err(Error::bad("検索語は256文字以内で入力してください"));
    }
    if query.mode == "vector" {
        return vector(&app, query.q.trim(), None).await.map(Json);
    }
    let fuzzy = match query.mode.as_str() {
        "exact" => false,
        "fuzzy" => true,
        _ => return Err(Error::bad("選択した検索方法は利用できません")),
    };
    let terms: Vec<String> = if fuzzy {
        query
            .q
            .split([' ', '　'])
            .filter(|term| !term.is_empty())
            .map(|term| normalize(term).0)
            .collect()
    } else {
        vec![query.q]
    };
    if terms.is_empty() || terms[0].is_empty() || terms.iter().any(|term| term.contains('\0')) {
        return Ok(Json(Vec::new()));
    }
    let mut hits = Vec::new();
    let mut cursor = i64::MAX;
    loop {
        let rows: Vec<Candidate> = sqlx::query_as(
            "SELECT t.id, t.session_id, t.ordinal, s.name AS title, t.prompt, t.answer
             FROM turns t JOIN sessions s ON s.id = t.session_id
             WHERE t.ordinal < $1 AND ($2 OR strpos(t.prompt, $3) > 0 OR strpos(t.answer, $3) > 0)
             ORDER BY t.ordinal DESC LIMIT 32",
        )
        .bind(cursor)
        .bind(fuzzy)
        .bind(&terms[0])
        .fetch_all(&app.db)
        .await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            cursor = row.ordinal;
            for (role, text) in [("assistant", &row.answer), ("user", &row.prompt)] {
                if let Some(ranges) = matches(text, &terms, fuzzy) {
                    hits.push(Hit {
                        id: row.id,
                        session_id: row.session_id,
                        title: row.title.clone(),
                        role,
                        parts: snippet(text, ranges[0].start, &ranges),
                    });
                    if hits.len() == MAX_HITS {
                        return Ok(Json(hits));
                    }
                }
            }
        }
        tokio::task::yield_now().await;
    }
    Ok(Json(hits))
}

pub async fn history_tool(app: &App, query: &str, scope: HistoryScope) -> serde_json::Value {
    use serde_json::json;

    let query = query.trim();
    if query.is_empty() || query.chars().count() > 256 || query.contains('\0') {
        return json!({ "error": "Provide a non-empty search query of at most 256 characters" });
    }
    match vector(app, query, Some(scope)).await {
        Ok(hits) => json!({ "results": hits }),
        Err(error) => json!({ "error": error.1 }),
    }
}

async fn vector(app: &App, query: &str, scope: Option<HistoryScope>) -> Result<Vec<Hit>> {
    if query.is_empty() || query.contains('\0') {
        return Ok(Vec::new());
    }
    let embeddings = app.embeddings.as_ref().ok_or(Error(
        StatusCode::SERVICE_UNAVAILABLE,
        "ベクトル検索が設定されていません",
    ))?;
    let embedding = embeddings.query(query).await.map_err(|error| {
        eprintln!("query embedding: {error}");
        Error(
            StatusCode::SERVICE_UNAVAILABLE,
            "ベクトル検索の準備ができていません。しばらくしてから再試行してください",
        )
    })?;
    let rows: Vec<VectorCandidate> = sqlx::query_as(
        "WITH best_chunks AS (
             SELECT DISTINCT ON (job_id) job_id, start_byte, embedding <=> $1::text::vector AS distance
             FROM message_embeddings
             WHERE $3::uuid IS NULL OR job_id IN (
                 SELECT j.id FROM message_embedding_jobs j
                 JOIN turns t ON t.id = j.turn_id
                 JOIN sessions s ON s.id = t.session_id
                 WHERE s.id <> $3 AND ($4::uuid IS NULL OR s.group_id = $4)
                   AND EXISTS (
                       SELECT 1 FROM sessions current_session
                       WHERE current_session.id = $3
                         AND ($4 IS NULL OR current_session.group_id = $4)
                   )
             )
             ORDER BY job_id, distance, start_byte
         ), top_messages AS (
             SELECT job_id, start_byte, distance FROM best_chunks
             ORDER BY distance, job_id DESC LIMIT $2
         )
         SELECT t.id, t.session_id, s.name AS title, j.role, m.start_byte,
                CASE j.role WHEN 'user' THEN t.prompt ELSE t.answer END AS body
         FROM top_messages m
         JOIN message_embedding_jobs j ON j.id = m.job_id
         JOIN turns t ON t.id = j.turn_id
         JOIN sessions s ON s.id = t.session_id
         ORDER BY m.distance, m.job_id DESC",
    )
    .bind(embedding)
    .bind(if scope.is_some() { 10_i64 } else { MAX_HITS as i64 })
    .bind(scope.map(|scope| scope.session_id))
    .bind(scope.and_then(|scope| scope.group_id))
    .fetch_all(&app.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Hit {
            id: row.id,
            session_id: row.session_id,
            title: row.title,
            role: if row.role == "user" {
                "user"
            } else {
                "assistant"
            },
            parts: snippet(&row.body, row.start_byte as usize, &[]),
        })
        .collect())
}

// Each normalized character keeps the original byte range, including kana plus dakuten.
fn normalize(text: &str) -> (String, Vec<Range<usize>>) {
    let mut normalized = String::new();
    let mut offsets = Vec::new();
    let mut source = text.char_indices().peekable();
    while let Some((start, original)) = source.next() {
        let mut end = start + original.len_utf8();
        let mut kana = original;
        if ('\u{ff66}'..='\u{ff9f}').contains(&original) {
            kana = std::iter::once(original).nfkc().next().unwrap();
        }
        if ('\u{3041}'..='\u{3096}').contains(&kana) || matches!(kana, 'ゝ' | 'ゞ') {
            kana = char::from_u32(kana as u32 + 0x60).unwrap();
        }
        if (('ァ'..='ヺ').contains(&kana) || kana == 'ヽ')
            && let Some(&(mark_start, mark)) = source.peek()
        {
            let mapped = match mark {
                '\u{ff9e}' | '\u{3099}' => '\u{3099}',
                '\u{ff9f}' | '\u{309a}' => '\u{309a}',
                _ => mark,
            };
            if matches!(mapped, '\u{3099}' | '\u{309a}')
                && let Some(composed) = unicode_normalization::char::compose(kana, mapped)
            {
                source.next();
                kana = composed;
                end = mark_start + mark.len_utf8();
            }
        }
        if ('\u{ff01}'..='\u{ff5e}').contains(&kana) {
            kana = char::from_u32(kana as u32 - 0xfee0).unwrap();
        }
        if kana == '　' {
            kana = ' ';
        }
        kana = kana.to_ascii_lowercase();
        normalized.push(kana);
        offsets.extend(std::iter::repeat_n(start..end, kana.len_utf8()));
    }
    (normalized, offsets)
}

fn matches(text: &str, terms: &[String], fuzzy: bool) -> Option<Vec<Range<usize>>> {
    let normalized;
    let offsets;
    let target = if fuzzy {
        (normalized, offsets) = normalize(text);
        normalized.as_str()
    } else {
        offsets = Vec::new();
        text
    };
    let mut ranges = Vec::new();
    for term in terms {
        let mut found = false;
        for (start, _) in target.match_indices(term) {
            found = true;
            let end = start + term.len();
            ranges.push(if fuzzy {
                offsets[start].start..offsets[end - 1].end
            } else {
                start..end
            });
        }
        if !found {
            return None;
        }
    }
    ranges.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && last.end >= range.start
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    Some(merged)
}

fn snippet(text: &str, anchor: usize, ranges: &[Range<usize>]) -> Vec<Part> {
    let prefix = &text[..anchor];
    let line_start = prefix.rfind('\n').map_or(0, |newline| newline + 1);
    let start = prefix
        .char_indices()
        .rev()
        .nth(24)
        .map_or(line_start, |(i, _)| i.max(line_start));
    let end = text[start..]
        .char_indices()
        .nth(180)
        .map_or(text.len(), |(i, _)| start + i);
    let mut parts = Vec::new();
    let mut cursor = start;
    let mut push = |text: &str, matched| {
        if !text.is_empty() {
            parts.push(Part {
                text: text.to_owned(),
                matched,
            });
        }
    };
    if start > 0 {
        push("…", false);
    }
    for range in ranges.iter().take_while(|range| range.start < end) {
        push(&text[cursor..range.start], false);
        cursor = range.end.min(end);
        push(&text[range.start..cursor], true);
    }
    push(&text[cursor..end], false);
    if end < text.len() {
        push("…", false);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_preserves_original_and_only_folds_allowed_characters() {
        let text = "先ｶﾞ ＡＢＣ１２３％ ①｡";
        let terms = ["abc123%", "が"].map(|s| normalize(s).0);
        let ranges = matches(text, &terms, true).unwrap();
        assert_eq!(&text[ranges[0].clone()], "ｶﾞ");
        assert_eq!(&text[ranges[1].clone()], "ＡＢＣ１２３％");
        for not_equivalent in ["1。", "。", "①。", "123%①"] {
            assert!(matches(text, &[normalize(not_equivalent).0], true).is_none());
        }
        assert!(matches("①", &["1".into()], true).is_none());
        assert!(matches("ｶﾞ", &["ガ".into(), "ない".into()], true).is_none());
    }

    #[test]
    fn exact_treats_symbols_and_line_breaks_as_literal() {
        assert_eq!(
            matches("a%_\nb", &["%_\n".into()], false).unwrap(),
            vec![1..4]
        );
        assert!(matches("Ａ", &["A".into()], false).is_none());
    }

    #[test]
    fn snippet_keeps_the_first_match_visible_after_line_breaks() {
        let text = "先頭\n\n\nｶﾞとガ";
        let ranges = matches(text, &["ガ".into()], true).unwrap();
        let parts = snippet(text, ranges[0].start, &ranges);
        assert_eq!(parts[0].text, "…");
        assert_eq!(parts[1].text, "ｶﾞ");
        assert!(parts[1].matched);
    }

    #[test]
    fn vector_snippet_shows_the_matching_chunk_without_highlight() {
        let text = "古い説明\nこの段落が候補";
        let parts = snippet(text, "古い説明\n".len(), &[]);
        assert_eq!(parts[0].text, "…");
        assert_eq!(parts[1].text, "この段落が候補");
        assert!(parts.iter().all(|part| !part.matched));
    }
}
