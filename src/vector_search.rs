use reqwest::{Client, Url};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use std::time::Duration;

const DIMENSIONS: usize = 384;
const CHUNK_BYTES: usize = 480;
const OVERLAP_BYTES: usize = 64;
const BATCH_SIZE: usize = 8;

type IndexResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone)]
pub struct Embeddings {
    http: Client,
    url: Url,
}

#[derive(FromRow)]
struct Job {
    id: i64,
    body: String,
}

impl Embeddings {
    pub fn from_env() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let url = match std::env::var("EMBEDDINGS_URL") {
            Ok(url) if !url.is_empty() => Url::parse(&url)?,
            Ok(_) | Err(std::env::VarError::NotPresent) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !matches!(url.scheme(), "http" | "https") {
            return Err("EMBEDDINGS_URL には HTTP(S) URL が必要です".into());
        }
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(20))
            .build()?;
        Ok(Some(Self { http, url }))
    }

    pub async fn query(&self, query: &str) -> IndexResult<String> {
        let mut vectors = self.embed(&[format!("query: {query}")]).await?;
        Ok(vectors.remove(0))
    }

    async fn embed(&self, inputs: &[String]) -> IndexResult<Vec<String>> {
        let vectors: Vec<Vec<f32>> = self
            .http
            .post(self.url.clone())
            .json(&json!({ "inputs": inputs, "normalize": true, "truncate": true }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if vectors.len() != inputs.len()
            || vectors.iter().any(|vector| {
                vector.len() != DIMENSIONS
                    || vector.iter().any(|value| !value.is_finite())
                    || vector.iter().all(|value| *value == 0.0)
            })
        {
            return Err("埋め込みサービスが無効なベクトルを返しました".into());
        }
        // Bind pgvector's text representation as a parameter rather than interpolating SQL.
        Ok(vectors
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<_, _>>()?)
    }

    pub async fn index_history(self, db: PgPool) {
        loop {
            let next = sqlx::query_as::<_, Job>(
                "SELECT j.id, CASE j.role WHEN 'user' THEN t.prompt ELSE t.answer END AS body
                 FROM message_embedding_jobs j JOIN turns t ON t.id = j.turn_id
                 WHERE j.next_attempt_at <= now()
                 ORDER BY j.next_attempt_at, j.id LIMIT 1",
            )
            .fetch_optional(&db)
            .await;
            match next {
                Ok(Some(job)) => {
                    if let Err(error) = self.index_message(&db, &job).await {
                        eprintln!("message embedding: {error}");
                        if let Err(error) = sqlx::query(
                            "UPDATE message_embedding_jobs SET next_attempt_at = now() + interval '30 seconds'
                             WHERE id = $1 AND next_attempt_at IS NOT NULL",
                        )
                        .bind(job.id)
                        .execute(&db)
                        .await
                        {
                            eprintln!("message embedding retry: {error}");
                        }
                        tokio::time::sleep(Duration::from_secs(2)).await;
                    }
                }
                Ok(None) => tokio::time::sleep(Duration::from_secs(1)).await,
                Err(error) => {
                    eprintln!("message embedding queue: {error}");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    async fn index_message(&self, db: &PgPool, job: &Job) -> IndexResult<()> {
        let chunks = chunks(&job.body);
        let mut vectors = Vec::with_capacity(chunks.len());
        for batch in chunks.chunks(BATCH_SIZE) {
            let inputs: Vec<_> = batch
                .iter()
                .map(|(_, chunk)| format!("passage: {chunk}"))
                .collect();
            vectors.extend(self.embed(&inputs).await?);
        }

        let mut tx = db.begin().await?;
        // An edited or deleted message loses its old job ID, including while inference is in flight.
        let completed = sqlx::query(
            "UPDATE message_embedding_jobs SET next_attempt_at = NULL
             WHERE id = $1 AND next_attempt_at IS NOT NULL",
        )
        .bind(job.id)
        .execute(&mut *tx)
        .await?;
        if completed.rows_affected() > 0 && !vectors.is_empty() {
            let offsets: Vec<_> = chunks.iter().map(|(start, _)| *start as i32).collect();
            sqlx::query(
                "INSERT INTO message_embeddings (job_id, start_byte, embedding)
                 SELECT $1, start_byte, embedding::vector
                 FROM unnest($2::integer[], $3::text[]) AS chunk(start_byte, embedding)",
            )
            .bind(job.id)
            .bind(offsets)
            .bind(vectors)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

fn chunks(body: &str) -> Vec<(usize, &str)> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < body.len() {
        let end = body.floor_char_boundary((start + CHUNK_BYTES).min(body.len()));
        let chunk = &body[start..end];
        if !chunk.trim().is_empty() {
            chunks.push((start, chunk));
        }
        if end == body.len() {
            break;
        }
        start = body.floor_char_boundary(end - OVERLAP_BYTES);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_cover_the_end_of_long_mixed_language_messages_and_overlap() {
        let body = format!("{}末尾", "あbc✅".repeat(110));
        let chunks = chunks(&body);
        assert!(chunks.len() > 1);
        assert_eq!(chunks[0].0, 0);
        assert!(chunks.last().unwrap().1.ends_with("末尾"));
        assert!(chunks.iter().all(|(_, chunk)| chunk.len() <= CHUNK_BYTES));
        for pair in chunks.windows(2) {
            let (start, text) = pair[0];
            let (next_start, _) = pair[1];
            assert!(next_start > start);
            assert!(start + text.len() - next_start >= OVERLAP_BYTES);
        }
        assert!(super::chunks("　\n\t ").is_empty());
    }
}
