//! Profiles & follows (Khetm Stage 2; master plan §4.1, §4.5).
//!
//! A public profile is the social face of an account: display name,
//! bio, website, avatar, and follow/library counts. Email and role
//! are never exposed here.
//!
//! Following is always open — no approval, unfollow any time — and
//! is fully independent of permissions: the permission engine never
//! consults the follow graph, so following can never leak access to
//! restricted content. To keep it from becoming an existence oracle,
//! following a file requires already being able to read it, and
//! following a library requires being able to see it.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::config::DISPLAY_NAME_MAX_CHARS;
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, Capability};

use super::{Actor, RequestMeta};

/// Maximum bio length, in characters.
pub const BIO_MAX_CHARS: usize = 500;
/// Maximum website length, in characters.
pub const WEBSITE_MAX_CHARS: usize = 200;

/// A user's public profile.
#[derive(Debug, Clone, Serialize)]
pub struct PublicProfile {
    pub id: String,
    pub display_name: String,
    pub bio: String,
    pub website: String,
    /// `/api/v1/users/{id}/avatar` when an avatar is set.
    pub avatar_url: Option<String>,
    pub follower_count: i64,
    pub following_count: i64,
    /// Libraries this user owns.
    pub library_count: i64,
    /// Whether the caller follows this user.
    pub is_following: bool,
    pub is_self: bool,
    pub created_at: i64,
}

/// Update-own-profile request body; absent fields stay unchanged.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub bio: Option<String>,
    pub website: Option<String>,
}

/// One follow relationship, with the target's display name.
#[derive(Debug, Clone, Serialize)]
pub struct FollowTarget {
    /// `user` | `library` | `file`.
    pub target_kind: String,
    pub target_id: String,
    pub name: String,
    pub created_at: i64,
}

fn social_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    target_type: &str,
    target_id: &str,
    details: serde_json::Value,
) -> ActivityEvent {
    ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some(target_type.to_string()),
        target_id: Some(target_id.to_string()),
        file_id: if target_type == "file" {
            Some(target_id.to_string())
        } else {
            None
        },
        outcome: Outcome::Success,
        file_name_snapshot: None,
        file_path_snapshot: None,
        version_id: None,
        details,
        correlation_id: meta.correlation_id.clone(),
    }
}

/// Whether `follower_id` follows one target.
pub async fn is_following(
    db: &Db,
    follower_id: &str,
    target_kind: &str,
    target_id: &str,
) -> AppResult<bool> {
    let following: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM follows \
         WHERE follower_id = ? AND target_kind = ? AND target_id = ?)",
    )
    .bind(follower_id)
    .bind(target_kind)
    .bind(target_id)
    .fetch_one(db.pool())
    .await?;
    Ok(following)
}

/// Fetch a user's public profile. `NotFound` for unknown users.
pub async fn get_profile(db: &Db, actor: &Actor, user_id: &str) -> AppResult<PublicProfile> {
    let row: Option<(String, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT display_name, bio, website, avatar_blob_hash, created_at \
         FROM users WHERE id = ?",
    )
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?;
    let (display_name, bio, website, avatar_blob_hash, created_at) =
        row.ok_or(AppError::NotFound)?;
    // Suspended accounts are hidden from other users (admins and
    // the user themself excepted); the profile is preserved. A
    // block in either direction hides the profile the same way.
    if !actor.is_admin
        && actor.user_id != user_id
        && (super::trust::is_suspended(db, user_id).await?
            || super::trust::is_blocked_pair(db, &actor.user_id, user_id).await?)
    {
        return Err(AppError::NotFound);
    }
    let follower_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM follows WHERE target_kind = 'user' AND target_id = ?",
    )
    .bind(user_id)
    .fetch_one(db.pool())
    .await?;
    let following_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM follows WHERE follower_id = ?")
            .bind(user_id)
            .fetch_one(db.pool())
            .await?;
    let library_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM libraries WHERE owner_id = ?")
            .bind(user_id)
            .fetch_one(db.pool())
            .await?;
    Ok(PublicProfile {
        avatar_url: avatar_blob_hash.map(|_| format!("/api/v1/users/{user_id}/avatar")),
        id: user_id.to_string(),
        display_name,
        bio,
        website,
        follower_count,
        following_count,
        library_count,
        is_following: is_following(db, &actor.user_id, "user", user_id).await?,
        is_self: actor.user_id == user_id,
        created_at,
    })
}

/// Update the caller's own public profile fields.
pub async fn update_my_profile(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &UpdateProfileRequest,
) -> AppResult<PublicProfile> {
    let current: Option<(String, String, String)> =
        sqlx::query_as("SELECT display_name, bio, website FROM users WHERE id = ?")
            .bind(&actor.user_id)
            .fetch_optional(db.pool())
            .await?;
    let (mut display_name, mut bio, mut website) = current.ok_or(AppError::NotFound)?;
    if let Some(name) = &req.display_name {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > DISPLAY_NAME_MAX_CHARS {
            return Err(AppError::validation_failed("profile.invalid_display_name"));
        }
        display_name = trimmed.to_string();
    }
    if let Some(new_bio) = &req.bio {
        if new_bio.chars().count() > BIO_MAX_CHARS {
            return Err(AppError::validation_failed("profile.bio_too_long"));
        }
        bio = new_bio.clone();
    }
    if let Some(new_website) = &req.website {
        let trimmed = new_website.trim();
        let valid = trimmed.is_empty()
            || ((trimmed.starts_with("https://") || trimmed.starts_with("http://"))
                && trimmed.chars().count() <= WEBSITE_MAX_CHARS);
        if !valid {
            return Err(AppError::validation_failed("profile.invalid_website"));
        }
        website = trimmed.to_string();
    }
    let event = social_event(
        actor,
        meta,
        "profile.updated",
        "user",
        &actor.user_id,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE users SET display_name = ?, bio = ?, website = ?, updated_at = ? \
         WHERE id = ?",
    )
    .bind(&display_name)
    .bind(&bio)
    .bind(&website)
    .bind(now_epoch_ms())
    .bind(&actor.user_id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    get_profile(db, actor, &actor.user_id).await
}

fn validate_target_kind(kind: &str) -> AppResult<&str> {
    match kind {
        "user" | "library" | "file" => Ok(kind),
        _ => Err(AppError::validation_failed("follow.invalid_target_kind")),
    }
}

/// Follow a user, library or file. Always open, idempotent, and
/// never an access grant (see module docs).
pub async fn follow(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    target_kind: &str,
    target_id: &str,
) -> AppResult<()> {
    let target_kind = validate_target_kind(target_kind)?;
    match target_kind {
        "user" => {
            if target_id == actor.user_id {
                return Err(AppError::validation_failed("follow.self"));
            }
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
                    .bind(target_id)
                    .fetch_one(db.pool())
                    .await?;
            if !exists {
                return Err(AppError::NotFound);
            }
            // User blocking (Stage 4): no following across a block.
            if super::trust::is_blocked_pair(db, &actor.user_id, target_id).await? {
                return Err(AppError::Forbidden);
            }
        }
        "library" => {
            // Must be visible to the caller (404 otherwise).
            super::libraries::get_library(db, actor, target_id).await?;
        }
        _ => {
            // Files: only what the caller can already read.
            if !permissions::can(db, Some(actor), "file", target_id, Capability::Read).await? {
                return Err(AppError::NotFound);
            }
        }
    }
    let event = social_event(
        actor,
        meta,
        "follow.created",
        target_kind,
        target_id,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO follows (follower_id, target_kind, target_id, created_at) \
         VALUES (?, ?, ?, ?)",
    )
    .bind(&actor.user_id)
    .bind(target_kind)
    .bind(target_id)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted != 0 {
        audit_record(&mut tx, &event).await?;
        let mut activity =
            super::feed::NewActivity::new(&actor.user_id, super::feed::ActivityType::FollowCreated)
                .target(target_kind, target_id);
        activity = match target_kind {
            "library" => activity.library(target_id),
            "file" => activity.node("file", target_id),
            _ => activity,
        };
        super::feed::record(&mut tx, &activity).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Unfollow a target. Idempotent.
pub async fn unfollow(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    target_kind: &str,
    target_id: &str,
) -> AppResult<()> {
    let target_kind = validate_target_kind(target_kind)?;
    let event = social_event(
        actor,
        meta,
        "follow.removed",
        target_kind,
        target_id,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    let removed = sqlx::query(
        "DELETE FROM follows WHERE follower_id = ? AND target_kind = ? AND target_id = ?",
    )
    .bind(&actor.user_id)
    .bind(target_kind)
    .bind(target_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if removed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// List what the caller follows, optionally one kind only. Names are
/// resolved live; targets that no longer exist are omitted.
pub async fn list_following(
    db: &Db,
    actor: &Actor,
    target_kind: Option<&str>,
    limit: i64,
) -> AppResult<Vec<FollowTarget>> {
    if let Some(kind) = target_kind {
        validate_target_kind(kind)?;
    }
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT target_kind, target_id, created_at FROM follows \
         WHERE follower_id = ? AND (? IS NULL OR target_kind = ?) \
         ORDER BY created_at DESC, target_id DESC LIMIT ?",
    )
    .bind(&actor.user_id)
    .bind(target_kind)
    .bind(target_kind)
    .bind(limit.clamp(1, 500))
    .fetch_all(db.pool())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (kind, id, created_at) in rows {
        let name: Option<String> = match kind.as_str() {
            "user" => {
                sqlx::query_scalar("SELECT display_name FROM users WHERE id = ?")
                    .bind(&id)
                    .fetch_optional(db.pool())
                    .await?
            }
            "library" => {
                sqlx::query_scalar("SELECT name FROM libraries WHERE id = ?")
                    .bind(&id)
                    .fetch_optional(db.pool())
                    .await?
            }
            _ => {
                sqlx::query_scalar("SELECT name FROM files WHERE id = ? AND is_deleted = 0")
                    .bind(&id)
                    .fetch_optional(db.pool())
                    .await?
            }
        };
        if let Some(name) = name {
            out.push(FollowTarget {
                target_kind: kind,
                target_id: id,
                name,
                created_at,
            });
        }
    }
    Ok(out)
}

/// List a user's followers (public profiles, lite shape via
/// [`FollowTarget`] with kind `user`).
pub async fn list_followers(db: &Db, user_id: &str, limit: i64) -> AppResult<Vec<FollowTarget>> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
        .bind(user_id)
        .fetch_one(db.pool())
        .await?;
    if !exists {
        return Err(AppError::NotFound);
    }
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT f.follower_id, u.display_name, f.created_at \
         FROM follows f JOIN users u ON u.id = f.follower_id \
         WHERE f.target_kind = 'user' AND f.target_id = ? \
         ORDER BY f.created_at DESC, f.follower_id DESC LIMIT ?",
    )
    .bind(user_id)
    .bind(limit.clamp(1, 500))
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, created_at)| FollowTarget {
            target_kind: "user".to_string(),
            target_id: id,
            name,
            created_at,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    async fn test_db() -> Db {
        let pool = SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory pool");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations must apply");
        Db::from_pool(pool)
    }

    async fn seed_user(db: &Db, id: &str) {
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, display_name, created_at, updated_at) \
             VALUES (?, ?, 'x', ?, 0, 0)",
        )
        .bind(id)
        .bind(format!("{id}@example.invalid"))
        .bind(id)
        .execute(db.pool())
        .await
        .expect("seed user");
    }

    #[tokio::test]
    async fn profile_and_follow_graph() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        seed_user(&db, "bob").await;
        let alice = Actor::new("alice", false);
        let bob = Actor::new("bob", false);
        let meta = RequestMeta::default();

        let profile = update_my_profile(
            &db,
            &alice,
            &meta,
            &UpdateProfileRequest {
                display_name: Some("Alice A.".to_string()),
                bio: Some("Archivist".to_string()),
                website: Some("https://example.invalid".to_string()),
            },
        )
        .await
        .expect("update profile");
        assert_eq!(profile.display_name, "Alice A.");
        assert_eq!(profile.bio, "Archivist");
        assert!(profile.is_self);
        assert!(
            update_my_profile(
                &db,
                &alice,
                &meta,
                &UpdateProfileRequest {
                    website: Some("javascript:alert(1)".to_string()),
                    ..UpdateProfileRequest::default()
                },
            )
            .await
            .is_err()
        );

        // Follow is open and idempotent; self-follow is rejected.
        follow(&db, &bob, &meta, "user", "alice")
            .await
            .expect("follow");
        follow(&db, &bob, &meta, "user", "alice")
            .await
            .expect("follow again");
        assert!(follow(&db, &alice, &meta, "user", "alice").await.is_err());
        let seen_by_bob = get_profile(&db, &bob, "alice").await.expect("profile");
        assert_eq!(seen_by_bob.follower_count, 1);
        assert!(seen_by_bob.is_following);
        let followers = list_followers(&db, "alice", 50).await.expect("followers");
        assert_eq!(followers.len(), 1);
        assert_eq!(followers[0].target_id, "bob");

        unfollow(&db, &bob, &meta, "user", "alice")
            .await
            .expect("unfollow");
        let after = get_profile(&db, &bob, "alice").await.expect("profile");
        assert_eq!(after.follower_count, 0);
        assert!(!after.is_following);
    }

    #[tokio::test]
    async fn following_never_grants_access() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "fan-1").await;
        sqlx::query(
            "INSERT INTO folders (id, parent_id, owner_id, name, version, is_deleted, created_at, updated_at) \
             VALUES ('root-1', NULL, 'owner-1', 'Drive', 1, 0, 0, 0)",
        )
        .execute(db.pool())
        .await
        .expect("seed root");
        sqlx::query(
            "INSERT INTO files (id, folder_id, owner_id, name, category, is_deleted, sharing_mode, created_at, updated_at) \
             VALUES ('file-1', 'root-1', 'owner-1', 'secret.txt', 'other', 0, 'private', 0, 0)",
        )
        .execute(db.pool())
        .await
        .expect("seed private file");
        let fan = Actor::new("fan-1", false);
        let meta = RequestMeta::default();
        // A private file cannot even be followed (no oracle)…
        assert!(follow(&db, &fan, &meta, "file", "file-1").await.is_err());
        // …and following the owner changes nothing about access.
        follow(&db, &fan, &meta, "user", "owner-1")
            .await
            .expect("follow owner");
        assert!(
            !permissions::can(&db, Some(&fan), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        // Public file: followable, still no download implied.
        sqlx::query("UPDATE files SET sharing_mode = 'public' WHERE id = 'file-1'")
            .execute(db.pool())
            .await
            .expect("make public");
        follow(&db, &fan, &meta, "file", "file-1")
            .await
            .expect("follow public file");
        assert!(
            permissions::can(&db, Some(&fan), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !permissions::can(&db, Some(&fan), "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        let following = list_following(&db, &fan, Some("file"), 50)
            .await
            .expect("list following");
        assert_eq!(following.len(), 1);
        assert_eq!(following[0].name, "secret.txt");
    }
}
