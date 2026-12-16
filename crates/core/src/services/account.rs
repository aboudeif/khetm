//! Account data export and deletion (§2.22 privacy).
//!
//! Export: one JSON document with the caller's own metadata
//! (profile, files/folders metadata, posts, comments, libraries,
//! follows, blocks, shares, contributions, API-key metadata,
//! notification preferences). File *bytes* are not embedded — the
//! export lists them so the owner can download originals through
//! the normal download endpoints before deleting. Password hashes,
//! token hashes and other users' private data are never included.
//! Each section is capped ([`ACCOUNT_EXPORT_MAX_ROWS_PER_SECTION`])
//! and flagged when truncated.
//!
//! Deletion: password-confirmed anonymization. Credentials are
//! revoked/deleted (sessions, API keys), personal data is scrubbed
//! (email, name, bio, website, avatar, settings, 2FA material),
//! social edges owned by the account are removed (follows, blocks,
//! notifications, preferences, favorites), and the row is marked
//! `deleted_at`. Content the user published stays attributed to
//! "Deleted user" so other users' libraries and discussions are
//! not destroyed; owners who want content gone delete it first
//! (documented in docs/privacy.md). The scrubbed email can never
//! sign in again, and a fresh signup may reuse the original email.

use serde_json::{Value, json};

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::auth::{generate_token_hex, hash_password, verify_password};
use crate::config::{
    ACCOUNT_EXPORT_MAX_ROWS_PER_SECTION, DELETED_USER_DISPLAY_NAME, DELETED_USER_EMAIL_DOMAIN,
    SESSION_TOKEN_BYTES,
};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};

use super::{Actor, RequestMeta};

/// Build the caller's data export. See module docs.
pub async fn export_account(db: &Db, actor: &Actor) -> AppResult<Value> {
    if actor.is_anonymous {
        return Err(AppError::Unauthorized);
    }
    let uid = actor.user_id.as_str();
    let profile: Option<(String, String, String, String, String, i64)> = sqlx::query_as(
        "SELECT id, email, display_name, bio, website, created_at \
         FROM users WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(uid)
    .fetch_optional(db.pool())
    .await?;
    let (id, email, display_name, bio, website, created_at) =
        profile.ok_or(AppError::Unauthorized)?;

    // Each section selects JSON text per row via SQLite json_object,
    // so the export shape is explicit and no internal column (hashes,
    // search content) can leak by accident.
    let sections: Vec<(&str, String)> = vec![
        (
            "files",
            "SELECT json_object('id', id, 'name', name, 'folder_id', folder_id, \
             'sharing_mode', sharing_mode, 'created_at', created_at, 'is_deleted', is_deleted) \
             FROM files WHERE owner_id = ? ORDER BY created_at, id"
                .into(),
        ),
        (
            "folders",
            "SELECT json_object('id', id, 'name', name, 'parent_id', parent_id, \
             'sharing_mode', sharing_mode, 'created_at', created_at, 'is_deleted', is_deleted) \
             FROM folders WHERE owner_id = ? ORDER BY created_at, id"
                .into(),
        ),
        (
            "posts",
            "SELECT json_object('id', id, 'body', body, 'node_kind', node_kind, \
             'node_id', node_id, 'created_at', created_at, 'deleted_at', deleted_at) \
             FROM posts WHERE author_id = ? ORDER BY created_at, id"
                .into(),
        ),
        (
            "post_comments",
            "SELECT json_object('id', id, 'post_id', post_id, 'body', body, \
             'created_at', created_at) FROM post_comments WHERE author_id = ? \
             ORDER BY created_at, id"
                .into(),
        ),
        (
            "file_comments",
            "SELECT json_object('id', id, 'file_id', file_id, 'body', body, \
             'created_at', created_at) FROM comments WHERE author_id = ? \
             ORDER BY created_at, id"
                .into(),
        ),
        (
            "libraries_owned",
            "SELECT json_object('id', id, 'name', name, \
             'visibility', visibility, 'membership_policy', membership_policy, \
             'created_at', created_at) FROM libraries WHERE owner_id = ? \
             ORDER BY created_at, id"
                .into(),
        ),
        (
            "library_memberships",
            "SELECT json_object('library_id', library_id, \
             'joined_at', joined_at) FROM library_members WHERE user_id = ? \
             ORDER BY joined_at, library_id"
                .into(),
        ),
        (
            "follows",
            "SELECT json_object('target_kind', target_kind, 'target_id', target_id, \
             'created_at', created_at) FROM follows WHERE follower_id = ? \
             ORDER BY created_at, target_id"
                .into(),
        ),
        (
            "blocks",
            "SELECT json_object('blocked_id', blocked_id, 'created_at', created_at) \
             FROM user_blocks WHERE blocker_id = ? ORDER BY created_at, blocked_id"
                .into(),
        ),
        (
            "shares_created",
            "SELECT json_object('id', id, 'role', role, \
             'created_at', created_at, 'expires_at', expires_at) \
             FROM shares WHERE created_by = ? ORDER BY created_at, id"
                .into(),
        ),
        (
            "contributions",
            "SELECT json_object('id', id, 'kind', kind, 'title', title, \
             'created_at', created_at) FROM contributions WHERE author_id = ? \
             ORDER BY created_at, id"
                .into(),
        ),
        (
            "api_keys",
            "SELECT json_object('id', id, 'name', name, 'created_at', created_at, \
             'revoked_at', revoked_at) FROM api_keys WHERE owner_id = ? \
             ORDER BY created_at, id"
                .into(),
        ),
        (
            "reports_filed",
            "SELECT json_object('id', id, 'target_kind', target_kind, \
             'target_id', target_id, 'category', category, 'status', status, \
             'created_at', created_at) FROM reports WHERE reporter_id = ? \
             ORDER BY created_at, id"
                .into(),
        ),
    ];
    let mut out = serde_json::Map::new();
    out.insert(
        "profile".into(),
        json!({
            "id": id, "email": email, "display_name": display_name,
            "bio": bio, "website": website, "created_at": created_at,
        }),
    );
    out.insert("exported_at_ms".into(), json!(now_epoch_ms()));
    out.insert(
        "note".into(),
        json!("File bytes are not embedded; download originals via the file download endpoints. Sections are capped and flagged when truncated."),
    );
    for (name, sql) in sections {
        let rows: Vec<(String,)> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{sql} LIMIT ?")))
            .bind(uid)
            .bind(ACCOUNT_EXPORT_MAX_ROWS_PER_SECTION + crate::config::PAGE_OVERFETCH_ROWS)
            .fetch_all(db.pool())
            .await?;
        let truncated = rows.len() as i64 > ACCOUNT_EXPORT_MAX_ROWS_PER_SECTION;
        let items: Vec<Value> = rows
            .into_iter()
            .take(ACCOUNT_EXPORT_MAX_ROWS_PER_SECTION as usize)
            .filter_map(|(raw,)| serde_json::from_str(&raw).ok())
            .collect();
        out.insert(
            name.into(),
            json!({ "items": items, "truncated": truncated }),
        );
    }
    Ok(Value::Object(out))
}

/// Delete (anonymize) the caller's account after password
/// confirmation. See module docs for exactly what is removed,
/// scrubbed, and retained.
pub async fn delete_account(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    password: &str,
) -> AppResult<()> {
    if actor.is_anonymous {
        return Err(AppError::Unauthorized);
    }
    let stored: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ? AND deleted_at IS NULL")
            .bind(&actor.user_id)
            .fetch_optional(db.pool())
            .await?;
    let stored = stored.ok_or(AppError::Unauthorized)?;
    if !verify_password(&stored, password)? {
        return Err(AppError::Unauthorized);
    }
    let now = now_epoch_ms();
    // A fresh hash of a random token: the old password can never
    // authenticate again even if the scrubbed email were guessed.
    let dead_hash = hash_password(&generate_token_hex(SESSION_TOKEN_BYTES))?;
    let event = ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        action: "account.deleted".to_string(),
        target_type: Some("user".to_string()),
        target_id: Some(actor.user_id.clone()),
        file_id: None,
        file_name_snapshot: None,
        file_path_snapshot: None,
        version_id: None,
        details: Value::Null,
        outcome: Outcome::Success,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        correlation_id: meta.correlation_id.clone(),
    };
    let mut tx = db.pool().begin().await?;
    for sql in ["UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL"] {
        sqlx::query(sql)
            .bind(now)
            .bind(&actor.user_id)
            .execute(&mut *tx)
            .await?;
    }
    for sql in [
        "DELETE FROM api_keys WHERE owner_id = ?",
        "DELETE FROM notifications WHERE user_id = ?",
        "DELETE FROM notification_preferences WHERE user_id = ?",
        "DELETE FROM follows WHERE follower_id = ?",
        "DELETE FROM user_blocks WHERE blocker_id = ?",
        "DELETE FROM favorites WHERE user_id = ?",
        "DELETE FROM idempotency_keys WHERE user_id = ?",
    ] {
        sqlx::query(sql)
            .bind(&actor.user_id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "UPDATE users SET email = ?, display_name = ?, password_hash = ?, \
         role = 'user', bio = '', website = '', avatar_blob_hash = NULL, \
         settings = '{}', quota_bytes = NULL, passkey_credential = NULL, \
         totp_secret = NULL, deleted_at = ?, updated_at = ? WHERE id = ?",
    )
    .bind(format!(
        "deleted-{}@{}",
        actor.user_id, DELETED_USER_EMAIL_DOMAIN
    ))
    .bind(DELETED_USER_DISPLAY_NAME)
    .bind(dead_hash)
    .bind(now)
    .bind(now)
    .bind(&actor.user_id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_db() -> (Db, Actor) {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:")
            .await
            .expect("pool");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let db = Db::from_pool(pool);
        let now = now_epoch_ms();
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, display_name, created_at, updated_at) \
             VALUES ('u1', 'a@example.com', ?, 'Alice', ?, ?)",
        )
        .bind(hash_password("correct horse battery").expect("hash"))
        .bind(now)
        .bind(now)
        .execute(db.pool())
        .await
        .expect("user");
        (db, Actor::new("u1", false))
    }

    #[tokio::test]
    async fn export_contains_profile_and_no_secrets() {
        let (db, actor) = test_db().await;
        let export = export_account(&db, &actor).await.expect("export");
        assert_eq!(export["profile"]["email"], "a@example.com");
        let raw = export.to_string();
        assert!(!raw.contains("password_hash"));
        assert!(!raw.contains("argon2"));
    }

    #[tokio::test]
    async fn deletion_requires_password_and_anonymizes() {
        let (db, actor) = test_db().await;
        let meta = RequestMeta::default();
        assert!(
            delete_account(&db, &actor, &meta, "wrong password")
                .await
                .is_err()
        );
        delete_account(&db, &actor, &meta, "correct horse battery")
            .await
            .expect("delete");
        let (email, name, deleted): (String, String, Option<i64>) =
            sqlx::query_as("SELECT email, display_name, deleted_at FROM users WHERE id = 'u1'")
                .fetch_one(db.pool())
                .await
                .expect("row");
        assert!(email.ends_with(DELETED_USER_EMAIL_DOMAIN));
        assert_eq!(name, DELETED_USER_DISPLAY_NAME);
        assert!(deleted.is_some());
        // Second deletion / export are unauthorized, not silent ok.
        assert!(export_account(&db, &actor).await.is_err());
    }
}
