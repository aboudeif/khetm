//! Replay protection for writes where a duplicate would cause
//! harm (§2.21), starting with post creation: a double-click, a
//! retried fetch, or a flaky network must not publish twice.
//!
//! Claim protocol: the first request with a given
//! `(user, endpoint, key)` inserts a claim row, performs the
//! operation, then stores its JSON response. A concurrent or later
//! request with the same key replays the stored response instead
//! of re-executing. Records are pruned after
//! [`IDEMPOTENCY_RETENTION_DAYS`].

use serde_json::Value;

use crate::config::{
    IDEMPOTENCY_CLAIM_MAX_POLLS, IDEMPOTENCY_CLAIM_POLL_MS, IDEMPOTENCY_KEY_MAX_CHARS,
    IDEMPOTENCY_KEY_MIN_CHARS, IDEMPOTENCY_RETENTION_DAYS, MILLIS_PER_DAY,
};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};

/// Validate a client-supplied Idempotency-Key.
pub fn validate_key(key: &str) -> AppResult<()> {
    let len = key.chars().count();
    if !(IDEMPOTENCY_KEY_MIN_CHARS..=IDEMPOTENCY_KEY_MAX_CHARS).contains(&len)
        || !key.chars().all(|c| c.is_ascii_graphic())
    {
        return Err(AppError::validation_failed("idempotency.invalid_key"));
    }
    Ok(())
}

/// Outcome of claiming a key.
pub enum Claim {
    /// This request owns the key and must execute + complete.
    Claimed,
    /// A previous request already completed; replay this response.
    Replay(Value),
}

/// Claim `(user, endpoint, key)` or return the stored replay.
/// Concurrent same-key requests wait briefly for the owner to
/// store its response, then replay it; if it never lands (owner
/// crashed mid-operation) the caller gets a conflict and may
/// retry with a fresh key.
pub async fn claim(db: &Db, user_id: &str, endpoint: &str, key: &str) -> AppResult<Claim> {
    validate_key(key)?;
    // Opportunistic retention pruning, bounded to this user's rows.
    let cutoff = now_epoch_ms() - IDEMPOTENCY_RETENTION_DAYS as i64 * MILLIS_PER_DAY;
    sqlx::query("DELETE FROM idempotency_keys WHERE user_id = ? AND created_at < ?")
        .bind(user_id)
        .bind(cutoff)
        .execute(db.pool())
        .await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO idempotency_keys \
         (user_id, endpoint, idempotency_key, response_json, created_at) \
         VALUES (?, ?, ?, '', ?)",
    )
    .bind(user_id)
    .bind(endpoint)
    .bind(key)
    .bind(now_epoch_ms())
    .execute(db.pool())
    .await?
    .rows_affected();
    if inserted != 0 {
        return Ok(Claim::Claimed);
    }
    for _ in 0..IDEMPOTENCY_CLAIM_MAX_POLLS {
        let stored: Option<String> = sqlx::query_scalar(
            "SELECT response_json FROM idempotency_keys \
             WHERE user_id = ? AND endpoint = ? AND idempotency_key = ?",
        )
        .bind(user_id)
        .bind(endpoint)
        .bind(key)
        .fetch_optional(db.pool())
        .await?;
        match stored {
            Some(raw) if !raw.is_empty() => {
                let value: Value = serde_json::from_str(&raw)?;
                return Ok(Claim::Replay(value));
            }
            Some(_) => {
                tokio::time::sleep(std::time::Duration::from_millis(IDEMPOTENCY_CLAIM_POLL_MS))
                    .await;
            }
            None => return Err(AppError::Conflict),
        }
    }
    Err(AppError::Conflict)
}

/// Store the completed response for a claimed key. On operation
/// failure the caller must [`release`] instead, so a retry with
/// the same key can execute.
pub async fn complete(
    db: &Db,
    user_id: &str,
    endpoint: &str,
    key: &str,
    response: &Value,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE idempotency_keys SET response_json = ? \
         WHERE user_id = ? AND endpoint = ? AND idempotency_key = ?",
    )
    .bind(response.to_string())
    .bind(user_id)
    .bind(endpoint)
    .bind(key)
    .execute(db.pool())
    .await?;
    Ok(())
}

/// Release a claim whose operation failed.
pub async fn release(db: &Db, user_id: &str, endpoint: &str, key: &str) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM idempotency_keys \
         WHERE user_id = ? AND endpoint = ? AND idempotency_key = ? AND response_json = ''",
    )
    .bind(user_id)
    .bind(endpoint)
    .bind(key)
    .execute(db.pool())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn claim_replay_and_release() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:")
            .await
            .expect("pool");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let db = Db::from_pool(pool);
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, display_name, created_at, updated_at) \
             VALUES ('u1', 'a@example.com', 'x', 'A', 0, 0)",
        )
        .execute(db.pool())
        .await
        .expect("user");
        assert!(matches!(
            claim(&db, "u1", "POST /posts", "key-12345678")
                .await
                .expect("claim"),
            Claim::Claimed
        ));
        complete(
            &db,
            "u1",
            "POST /posts",
            "key-12345678",
            &serde_json::json!({"id": "p1"}),
        )
        .await
        .expect("complete");
        match claim(&db, "u1", "POST /posts", "key-12345678")
            .await
            .expect("replay")
        {
            Claim::Replay(value) => assert_eq!(value["id"], "p1"),
            Claim::Claimed => panic!("must replay, not re-claim"),
        }
        // A different user with the same key is independent.
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, display_name, created_at, updated_at) \
             VALUES ('u2', 'b@example.com', 'x', 'B', 0, 0)",
        )
        .execute(db.pool())
        .await
        .expect("user2");
        assert!(matches!(
            claim(&db, "u2", "POST /posts", "key-12345678")
                .await
                .expect("claim2"),
            Claim::Claimed
        ));
        release(&db, "u2", "POST /posts", "key-12345678")
            .await
            .expect("release");
        assert!(matches!(
            claim(&db, "u2", "POST /posts", "key-12345678")
                .await
                .expect("reclaim"),
            Claim::Claimed
        ));
        assert!(validate_key("short").is_err());
    }
}
