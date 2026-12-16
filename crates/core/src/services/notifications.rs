//! In-app notifications (doc 02 FR-M6; Khetm §2.15, B-09).
//!
//! Kinds: the inherited file-comment kinds, share grants, and the
//! social kinds — follow, post comment/reaction, library
//! invitation/join-request/membership, live started, debate
//! started/argument, contribution created, moderation outcome and
//! appeal decision. Email/push are post-MVP.
//!
//! A notification never grants access. Recipients are resolved by
//! the causing service against current access, rows are written in
//! the same transaction as the causing change (NFR-R1), blocked
//! pairs never notify each other, and listing re-checks target
//! access: a notification whose target the recipient can no longer
//! reach carries no navigation path (`target_accessible = false`),
//! so revoked access is respected when opening old notifications.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{Sqlite, Transaction};

use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::types::{Cursor, Id, Page, PageParams, SortOrder};

/// Notification kinds (FR-M6, FL-22 "final look"). The stored strings
/// are the contract and are data, not code: see [`NOTIFICATION_KINDS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    Reply,
    Mention,
    TopLevel,
    ShareGranted,
    Follow,
    PostComment,
    PostReaction,
    LibraryInvitation,
    LibraryJoinRequest,
    LibraryMembership,
    LiveStarted,
    DebateStarted,
    DebateArgument,
    ContributionCreated,
    ModerationOutcome,
    ModerationAppeal,
}

impl NotificationKind {
    /// The stored string form.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Reply => "comment.reply",
            Self::Mention => "comment.mention",
            Self::TopLevel => "comment.top_level",
            Self::ShareGranted => "share.granted",
            Self::Follow => "social.follow",
            Self::PostComment => "post.comment",
            Self::PostReaction => "post.reaction",
            Self::LibraryInvitation => "library.invitation",
            Self::LibraryJoinRequest => "library.join_request",
            Self::LibraryMembership => "library.membership",
            Self::LiveStarted => "live.started",
            Self::DebateStarted => "debate.started",
            Self::DebateArgument => "debate.argument",
            Self::ContributionCreated => "contribution.created",
            Self::ModerationOutcome => "moderation.outcome",
            Self::ModerationAppeal => "moderation.appeal",
        }
    }

    /// Parse a stored string.
    pub fn from_db_value(value: &str) -> AppResult<Self> {
        Ok(match value {
            "comment.reply" => Self::Reply,
            "comment.mention" => Self::Mention,
            "comment.top_level" => Self::TopLevel,
            "share.granted" => Self::ShareGranted,
            "social.follow" => Self::Follow,
            "post.comment" => Self::PostComment,
            "post.reaction" => Self::PostReaction,
            "library.invitation" => Self::LibraryInvitation,
            "library.join_request" => Self::LibraryJoinRequest,
            "library.membership" => Self::LibraryMembership,
            "live.started" => Self::LiveStarted,
            "debate.started" => Self::DebateStarted,
            "debate.argument" => Self::DebateArgument,
            "contribution.created" => Self::ContributionCreated,
            "moderation.outcome" => Self::ModerationOutcome,
            "moderation.appeal" => Self::ModerationAppeal,
            _ => return Err(AppError::validation_failed("notification.unknown_kind")),
        })
    }
}

/// The authoritative list of notification kinds (NFR-C5: data, not an
/// inline table in a handler). Migration 0046's CHECK mirrors this.
pub const NOTIFICATION_KINDS: [&str; 16] = [
    "comment.reply",
    "comment.mention",
    "comment.top_level",
    "share.granted",
    "social.follow",
    "post.comment",
    "post.reaction",
    "library.invitation",
    "library.join_request",
    "library.membership",
    "live.started",
    "debate.started",
    "debate.argument",
    "contribution.created",
    "moderation.outcome",
    "moderation.appeal",
];

/// One per-kind notification preference (FL-34 "final look"): whether
/// the user wants notifications of this kind. Absent rows mean
/// enabled (the default); only explicit opt-outs are stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationPreference {
    pub kind: String,
    pub enabled: bool,
}

/// Client-supplied preference update body
/// (`PATCH /api/v1/notifications/preferences`).
#[derive(Debug, Clone, Deserialize)]
pub struct SetPreferencesRequest {
    pub preferences: Vec<NotificationPreference>,
}

/// One notification as returned to its owner.
#[derive(Debug, Clone, Serialize)]
pub struct NotificationView {
    pub id: String,
    pub kind: String,
    pub file_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    pub file_name: Option<String>,
    pub comment_id: Option<String>,
    /// Who caused the notification, when known.
    pub actor_id: Option<String>,
    pub actor_name: Option<String>,
    pub actor_avatar_url: Option<String>,
    /// Navigation target kind: `user` | `post` | `library` |
    /// `live_session` | `debate` | `contribution` | `file` |
    /// `folder` | `report` | `appeal`.
    pub target_kind: Option<String>,
    pub target_id: Option<String>,
    /// Whether the recipient can still reach the target. When
    /// false, `navigation_path` is withheld (revoked access).
    pub target_accessible: bool,
    /// In-app path for the target, present only when accessible.
    pub navigation_path: Option<String>,
    pub is_read: bool,
    pub created_at: i64,
}

/// In-app navigation path for a notification target kind/id.
/// Data, not per-handler string building (B-09).
pub fn navigation_path(target_kind: &str, target_id: &str) -> Option<String> {
    Some(match target_kind {
        "user" => format!("/users/{target_id}"),
        "post" => format!("/posts/{target_id}"),
        "library" => format!("/libraries/{target_id}"),
        "live_session" => format!("/live/{target_id}"),
        "debate" => format!("/debates/{target_id}"),
        "contribution" => format!("/contributions/{target_id}"),
        "file" | "folder" => format!("/content/{target_id}"),
        "report" | "appeal" => "/notifications".to_string(),
        _ => return None,
    })
}

#[derive(Debug, sqlx::FromRow)]
struct NotificationRow {
    id: String,
    kind: String,
    file_id: Option<String>,
    folder_id: Option<String>,
    file_name: Option<String>,
    comment_id: Option<String>,
    actor_id: Option<String>,
    actor_name: Option<String>,
    actor_avatar_hash: Option<String>,
    target_kind: Option<String>,
    target_id: Option<String>,
    is_read: i64,
    created_at: i64,
}

/// Whether `user_id` wants notifications of `kind`: `false` only when
/// an explicit opt-out row exists (FL-34). No row means enabled (the
/// default). Read inside the caller's transaction so the check and
/// the insert commit or roll back together.
async fn kind_enabled_in_tx(
    tx: &mut Transaction<'_, Sqlite>,
    user_id: &str,
    kind: &str,
) -> AppResult<bool> {
    let enabled: Option<i64> = sqlx::query_scalar(
        "SELECT enabled FROM notification_preferences WHERE user_id = ? AND kind = ?",
    )
    .bind(user_id)
    .bind(kind)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(enabled.map(|value| value != 0).unwrap_or(true))
}

/// Insert a notification inside the caller's transaction. No-ops when
/// `recipient_id == actor_id` (you never notify yourself) — the caller
/// must already have verified the recipient has access to the file.
/// Also no-ops when the recipient disabled this kind (FL-34).
pub async fn notify(
    tx: &mut Transaction<'_, Sqlite>,
    recipient_id: &str,
    actor_id: &str,
    kind: NotificationKind,
    file_id: &str,
    comment_id: &str,
) -> AppResult<()> {
    if recipient_id == actor_id {
        return Ok(());
    }
    if !kind_enabled_in_tx(tx, recipient_id, kind.as_str()).await? {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO notifications (id, user_id, kind, file_id, folder_id, comment_id, actor_id, target_kind, target_id, is_read, created_at) \
         VALUES (?, ?, ?, ?, NULL, ?, ?, 'file', ?, 0, ?)",
    )
    .bind(Id::new().to_string())
    .bind(recipient_id)
    .bind(kind.as_str())
    .bind(file_id)
    .bind(comment_id)
    .bind(actor_id)
    .bind(file_id)
    .bind(now_epoch_ms())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Insert a `share.granted` notification inside the caller's
/// transaction (FL-22): the grantee learns a file or folder was
/// shared with them. Exactly one of `file_id` / `folder_id` is set.
/// No-ops when the recipient is the granter, and when the recipient
/// disabled the `share.granted` kind (FL-34). There is deliberately
/// no revoke counterpart: revocation is silent.
pub async fn notify_share_granted(
    tx: &mut Transaction<'_, Sqlite>,
    recipient_id: &str,
    actor_id: &str,
    file_id: Option<&str>,
    folder_id: Option<&str>,
) -> AppResult<()> {
    if recipient_id == actor_id {
        return Ok(());
    }
    if !kind_enabled_in_tx(tx, recipient_id, NotificationKind::ShareGranted.as_str()).await? {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO notifications (id, user_id, kind, file_id, folder_id, comment_id, actor_id, target_kind, target_id, is_read, created_at) \
         VALUES (?, ?, 'share.granted', ?, ?, NULL, ?, ?, ?, 0, ?)",
    )
    .bind(Id::new().to_string())
    .bind(recipient_id)
    .bind(file_id)
    .bind(folder_id)
    .bind(actor_id)
    .bind(if file_id.is_some() { "file" } else { "folder" })
    .bind(file_id.or(folder_id))
    .bind(now_epoch_ms())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Insert a social notification inside the caller's transaction
/// (B-09). No-ops for self-notification, a disabled kind, or a
/// blocked pair (either direction). The caller resolves recipients
/// against current access; listing re-checks access for navigation.
pub async fn notify_social(
    tx: &mut Transaction<'_, Sqlite>,
    recipient_id: &str,
    actor_id: &str,
    kind: NotificationKind,
    target_kind: &str,
    target_id: &str,
) -> AppResult<()> {
    if recipient_id == actor_id || recipient_id.is_empty() {
        return Ok(());
    }
    if !kind_enabled_in_tx(tx, recipient_id, kind.as_str()).await? {
        return Ok(());
    }
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_blocks \
         WHERE (blocker_id = ? AND blocked_id = ?) \
            OR (blocker_id = ? AND blocked_id = ?))",
    )
    .bind(recipient_id)
    .bind(actor_id)
    .bind(actor_id)
    .bind(recipient_id)
    .fetch_one(&mut **tx)
    .await?;
    if blocked {
        return Ok(());
    }
    let (file_id, folder_id) = match target_kind {
        "file" => (Some(target_id), None),
        "folder" => (None, Some(target_id)),
        _ => (None, None),
    };
    sqlx::query(
        "INSERT INTO notifications (id, user_id, kind, file_id, folder_id, comment_id, actor_id, target_kind, target_id, is_read, created_at) \
         VALUES (?, ?, ?, ?, ?, NULL, ?, ?, ?, 0, ?)",
    )
    .bind(Id::new().to_string())
    .bind(recipient_id)
    .bind(kind.as_str())
    .bind(file_id)
    .bind(folder_id)
    .bind(actor_id)
    .bind(target_kind)
    .bind(target_id)
    .bind(now_epoch_ms())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Notify every follower of a user/file/library target (live,
/// debate, contribution fan-out). Bounded by the follow graph;
/// each recipient still passes the preference/block checks in
/// [`notify_social`]. Recipients without target access are
/// filtered at listing time for navigation, and the causing
/// services only fan out for content followers could already see
/// when they followed it.
pub async fn notify_followers(
    tx: &mut Transaction<'_, Sqlite>,
    follow_target_kind: &str,
    follow_target_id: &str,
    actor_id: &str,
    kind: NotificationKind,
    target_kind: &str,
    target_id: &str,
) -> AppResult<()> {
    let followers: Vec<String> = sqlx::query_scalar(
        "SELECT follower_id FROM follows WHERE target_kind = ? AND target_id = ?",
    )
    .bind(follow_target_kind)
    .bind(follow_target_id)
    .fetch_all(&mut **tx)
    .await?;
    for follower in followers {
        notify_social(tx, &follower, actor_id, kind, target_kind, target_id).await?;
    }
    Ok(())
}

/// Per-kind notification preferences for a user (FL-34): every kind
/// in [`NOTIFICATION_KINDS`] with its effective setting — an explicit
/// row when one exists, enabled by default otherwise.
pub async fn get_notification_preferences(
    db: &Db,
    user_id: &str,
) -> AppResult<Vec<NotificationPreference>> {
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT kind, enabled FROM notification_preferences WHERE user_id = ?")
            .bind(user_id)
            .fetch_all(db.pool())
            .await?;
    let stored: HashMap<String, bool> = rows
        .into_iter()
        .map(|(kind, enabled)| (kind, enabled != 0))
        .collect();
    Ok(NOTIFICATION_KINDS
        .iter()
        .map(|kind| NotificationPreference {
            kind: kind.to_string(),
            enabled: stored.get(*kind).copied().unwrap_or(true),
        })
        .collect())
}

/// Store per-kind notification preferences (FL-34): each entry must
/// name a known kind (an unknown kind is a validation error, never
/// stored), and each is upserted in one transaction. Kinds absent
/// from the request keep their current setting.
pub async fn set_notification_preferences(
    db: &Db,
    user_id: &str,
    req: &SetPreferencesRequest,
) -> AppResult<Vec<NotificationPreference>> {
    for preference in &req.preferences {
        NotificationKind::from_db_value(&preference.kind)?;
    }
    let now_ms = now_epoch_ms();
    let mut tx = db.pool().begin().await?;
    for preference in &req.preferences {
        sqlx::query(
            "INSERT INTO notification_preferences (user_id, kind, enabled, updated_at) \
             VALUES (?, ?, ?, ?) \
             ON CONFLICT(user_id, kind) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
        )
        .bind(user_id)
        .bind(&preference.kind)
        .bind(i64::from(preference.enabled))
        .bind(now_ms)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    get_notification_preferences(db, user_id).await
}

/// List the caller's notifications, newest first, cursor-paginated on
/// `(created_at, id)` via the shared [`Cursor`].
pub async fn list_notifications(
    db: &Db,
    user_id: &str,
    params: &PageParams,
    order: SortOrder,
) -> AppResult<Page<NotificationView>> {
    let page_size = params.page_size();
    let cursor = params.cursor()?;
    let mut query = sqlx::QueryBuilder::new(
        "SELECT n.id, n.kind, n.file_id, n.folder_id, COALESCE(f.name, fo.name) AS file_name, \
         n.comment_id, n.actor_id, u.display_name AS actor_name, \
         u.avatar_blob_hash AS actor_avatar_hash, n.target_kind, n.target_id, \
         n.is_read, n.created_at \
         FROM notifications n LEFT JOIN files f ON f.id = n.file_id \
         LEFT JOIN folders fo ON fo.id = n.folder_id \
         LEFT JOIN users u ON u.id = n.actor_id WHERE n.user_id = ",
    );
    query.push_bind(user_id);
    if let Some(cursor) = &cursor {
        let op = order.keyset_op();
        query.push(" AND (n.created_at ");
        query.push(op);
        query.push(" ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (n.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND n.id ");
        query.push(op);
        query.push(" ");
        query.push_bind(&cursor.id);
        query.push("))");
    }
    query.push(" ORDER BY n.created_at ");
    query.push(order.sql());
    query.push(", n.id ");
    query.push(order.sql());
    query.push(" LIMIT ");
    query.push_bind(i64::from(page_size) + 1);
    let rows: Vec<NotificationRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let has_more = rows.len() > page_size as usize;
    let actor = super::Actor::new(user_id, false);
    let mut items: Vec<NotificationView> = Vec::new();
    for row in rows.into_iter().take(page_size as usize) {
        // Revoked access is respected: navigation is withheld when
        // the recipient can no longer reach the target (§2.15).
        let accessible = match (row.target_kind.as_deref(), row.target_id.as_deref()) {
            (Some(kind), Some(id)) => target_accessible(db, &actor, kind, id).await?,
            _ => false,
        };
        let navigation = if accessible {
            match (row.target_kind.as_deref(), row.target_id.as_deref()) {
                (Some(kind), Some(id)) => navigation_path(kind, id),
                _ => None,
            }
        } else {
            None
        };
        items.push(NotificationView {
            actor_avatar_url: match (&row.actor_id, &row.actor_avatar_hash) {
                (Some(id), hash) => super::avatar_url(id, hash.as_deref()),
                _ => None,
            },
            id: row.id,
            kind: row.kind,
            file_id: row.file_id.unwrap_or_default(),
            folder_id: row.folder_id,
            file_name: row.file_name,
            comment_id: row.comment_id,
            actor_id: row.actor_id,
            actor_name: row.actor_name,
            target_kind: row.target_kind,
            target_id: row.target_id,
            target_accessible: accessible,
            navigation_path: navigation,
            is_read: row.is_read != 0,
            created_at: row.created_at,
        });
    }
    let next_page_token = if has_more {
        items.last().map(|last| {
            Cursor {
                created_at_ms: last.created_at,
                id: last.id.clone(),
            }
            .encode()
        })
    } else {
        None
    };
    Ok(Page {
        items,
        next_page_token,
    })
}

/// Whether `actor` can still reach a notification target. Uses the
/// same visibility rules as the target's own endpoints; unknown
/// kinds are inaccessible rather than assumed reachable.
async fn target_accessible(
    db: &Db,
    actor: &super::Actor,
    target_kind: &str,
    target_id: &str,
) -> AppResult<bool> {
    Ok(match target_kind {
        "file" | "folder" => {
            crate::permissions::can(
                db,
                Some(actor),
                target_kind,
                target_id,
                crate::permissions::Capability::Read,
            )
            .await?
        }
        "library" => super::libraries::get_library(db, actor, target_id)
            .await
            .is_ok(),
        "post" => super::posts::get_post(db, actor, target_id).await.is_ok(),
        "live_session" => super::live::get_session(db, actor, target_id).await.is_ok(),
        "debate" => super::debates::get_debate(db, actor, target_id)
            .await
            .is_ok(),
        "contribution" => super::contributions::get_contribution(db, actor, target_id)
            .await
            .is_ok(),
        "user" => super::social::get_profile(db, actor, target_id)
            .await
            .is_ok(),
        // Own reports/appeals and moderation outcomes addressed to
        // the recipient are always openable by that recipient.
        "report" | "appeal" => true,
        _ => false,
    })
}

/// Number of unread notifications for a user.
pub async fn unread_count(db: &Db, user_id: &str) -> AppResult<i64> {
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = ? AND is_read = 0")
            .bind(user_id)
            .fetch_one(db.pool())
            .await?;
    Ok(count)
}

/// Mark one notification read. Only its owner may do so; anything else
/// is `NotFound` (never `Forbidden`, so ids cannot be probed).
pub async fn mark_notification_read(
    db: &Db,
    user_id: &str,
    notification_id: &str,
) -> AppResult<()> {
    let affected = sqlx::query(
        "UPDATE notifications SET is_read = 1 WHERE id = ? AND user_id = ? AND is_read = 0",
    )
    .bind(notification_id)
    .bind(user_id)
    .execute(db.pool())
    .await?
    .rows_affected();
    if affected == 0 {
        // Distinguish "already read" (fine, idempotent) from "not yours".
        let exists: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE id = ? AND user_id = ?")
                .bind(notification_id)
                .bind(user_id)
                .fetch_one(db.pool())
                .await?;
        if exists == 0 {
            return Err(AppError::NotFound);
        }
    }
    Ok(())
}

/// Mark all of the caller's notifications read.
pub async fn mark_all_read(db: &Db, user_id: &str) -> AppResult<u64> {
    let affected =
        sqlx::query("UPDATE notifications SET is_read = 1 WHERE user_id = ? AND is_read = 0")
            .bind(user_id)
            .execute(db.pool())
            .await?
            .rows_affected();
    Ok(affected)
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
             VALUES (?, ?, 'x', 'Test', 0, 0)",
        )
        .bind(id)
        .bind(format!("{id}@example.invalid"))
        .execute(db.pool())
        .await
        .expect("seed user");
    }

    #[test]
    fn kinds_round_trip_and_match_the_data_list() {
        for kind_str in NOTIFICATION_KINDS {
            let kind = NotificationKind::from_db_value(kind_str).expect("kind");
            assert_eq!(kind.as_str(), kind_str);
        }
        assert!(NotificationKind::from_db_value("email.sent").is_err());
    }

    #[tokio::test]
    async fn notification_preferences_default_enabled_and_opt_out_persists() {
        let db = test_db().await;
        seed_user(&db, "user-1").await;
        let prefs = get_notification_preferences(&db, "user-1")
            .await
            .expect("preferences");
        assert_eq!(prefs.len(), NOTIFICATION_KINDS.len());
        assert!(prefs.iter().all(|preference| preference.enabled));
        let updated = set_notification_preferences(
            &db,
            "user-1",
            &SetPreferencesRequest {
                preferences: vec![NotificationPreference {
                    kind: "share.granted".to_string(),
                    enabled: false,
                }],
            },
        )
        .await
        .expect("set preferences");
        let granted = updated
            .iter()
            .find(|preference| preference.kind == "share.granted")
            .expect("share.granted preference");
        assert!(!granted.enabled);
        // The other kinds keep their default (enabled).
        assert!(
            updated
                .iter()
                .filter(|preference| preference.kind != "share.granted")
                .all(|preference| preference.enabled)
        );
        // An unknown kind is rejected, never stored.
        let bad = set_notification_preferences(
            &db,
            "user-1",
            &SetPreferencesRequest {
                preferences: vec![NotificationPreference {
                    kind: "email.sent".to_string(),
                    enabled: false,
                }],
            },
        )
        .await;
        assert!(bad.is_err());
    }

    /// Per-kind recipient matrix (Wave 3): every social kind lands
    /// on exactly the intended recipient with the right target;
    /// self-notifications, blocked pairs and opt-outs suppress.
    #[tokio::test]
    async fn every_social_kind_reaches_only_its_recipient() {
        let db = test_db().await;
        for id in ["actor", "recipient", "bystander"] {
            seed_user(&db, id).await;
        }
        let cases: [(NotificationKind, &str); 12] = [
            (NotificationKind::Follow, "user"),
            (NotificationKind::PostComment, "post"),
            (NotificationKind::PostReaction, "post"),
            (NotificationKind::LibraryInvitation, "library"),
            (NotificationKind::LibraryJoinRequest, "library"),
            (NotificationKind::LibraryMembership, "library"),
            (NotificationKind::LiveStarted, "live_session"),
            (NotificationKind::DebateStarted, "debate"),
            (NotificationKind::DebateArgument, "debate"),
            (NotificationKind::ContributionCreated, "contribution"),
            (NotificationKind::ModerationOutcome, "report"),
            (NotificationKind::ModerationAppeal, "appeal"),
        ];
        let mut tx = db.pool().begin().await.expect("tx");
        for (kind, target_kind) in cases {
            notify_social(&mut tx, "recipient", "actor", kind, target_kind, "target-1")
                .await
                .expect("notify");
            // Self-notification is always suppressed.
            notify_social(&mut tx, "actor", "actor", kind, target_kind, "target-1")
                .await
                .expect("self notify");
        }
        tx.commit().await.expect("commit");
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT user_id, kind, target_kind FROM notifications ORDER BY kind")
                .fetch_all(db.pool())
                .await
                .expect("rows");
        assert_eq!(rows.len(), cases.len(), "one row per kind: {rows:?}");
        assert!(rows.iter().all(|(user, _, _)| user == "recipient"));
        for (kind, target_kind) in cases {
            assert!(
                rows.iter()
                    .any(|(_, k, t)| k == kind.as_str() && t == target_kind),
                "missing {} -> {target_kind}",
                kind.as_str()
            );
        }
        // Blocked pair: no notification either direction.
        sqlx::query(
            "INSERT INTO user_blocks (blocker_id, blocked_id, created_at) VALUES ('recipient', 'actor', 0)",
        )
        .execute(db.pool())
        .await
        .expect("block");
        let mut tx = db.pool().begin().await.expect("tx");
        notify_social(
            &mut tx,
            "recipient",
            "actor",
            NotificationKind::Follow,
            "user",
            "actor",
        )
        .await
        .expect("blocked notify");
        tx.commit().await.expect("commit");
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = 'recipient'")
                .fetch_one(db.pool())
                .await
                .expect("count");
        assert_eq!(count, cases.len() as i64);
    }
}
