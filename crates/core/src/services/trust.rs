//! Reports, moderation & user blocking (Khetm Stage 4; master
//! plan §10; design contract in `docs/architecture/trust.md`).
//!
//! Reports are the intake for copyright/content complaints.
//! Moderators (admins) work a queue and act: dismiss, restrict
//! (blocked state — the permission engine and library visibility
//! deny everyone but admins, immediately), unrestrict, remove
//! (soft delete / removed status), restore. Every action is
//! recorded in `moderation_actions` and the audit log, with or
//! without an originating report, so moderation is auditable
//! (Stage 4 acceptance) and restricted content cannot bypass
//! checks. Dispute procedure itself is unresolved decision #10 —
//! this builds the mechanism, not the policy.
//!
//! User blocking is mutual: content access across a block is
//! denied by the permission engine, follows/comments/reactions
//! across a block are rejected, and feeds/search hide blocked
//! actors. Blocking deletes nothing.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::types::{Cursor, Id, Page};

use super::{Actor, RequestMeta};

/// Reportable target kinds.
pub const REPORT_TARGET_KINDS: [&str; 12] = [
    "file",
    "folder",
    "library",
    "user",
    "post",
    "live_session",
    "debate",
    "contribution",
    "post_comment",
    "comment",
    "live_message",
    "debate_argument",
];
/// Appeal decision actions recorded in `moderation_actions`.
pub const APPEAL_ACTIONS: [&str; 2] = ["appeal_approved", "appeal_rejected"];
/// Maximum copyright-intake field length, in characters.
pub const COPYRIGHT_FIELD_MAX_CHARS: usize = 500;
/// Report categories.
pub const REPORT_CATEGORIES: [&str; 5] = ["copyright", "abuse", "spam", "privacy", "other"];
/// Moderation actions.
pub const MODERATION_ACTIONS: [&str; 7] = [
    "dismiss",
    "restrict",
    "unrestrict",
    "remove",
    "restore",
    "suspend",
    "unsuspend",
];
/// Maximum report details / moderation note length, in characters.
pub const REPORT_DETAILS_MAX_CHARS: usize = 2000;

/// One report, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct ReportView {
    pub id: String,
    pub reporter_id: String,
    pub reporter_name: String,
    pub target_kind: String,
    pub target_id: String,
    pub category: String,
    pub details: String,
    /// `open` | `dismissed` | `actioned`.
    pub status: String,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<i64>,
    pub resolution_note: String,
    /// Structured copyright intake (§2.19). Visible to moderators
    /// and the reporter only — never sent to the reported user.
    pub claimant_name: Option<String>,
    pub claimant_contact: Option<String>,
    pub original_work: Option<String>,
    pub evidence_url: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One moderation appeal (§2.19).
#[derive(Debug, Clone, Serialize)]
pub struct AppealView {
    pub id: String,
    pub appellant_id: String,
    pub appellant_name: String,
    pub appellant_avatar_url: Option<String>,
    pub report_id: Option<String>,
    pub target_kind: String,
    pub target_id: String,
    pub reason: String,
    /// `open` | `approved` | `rejected`.
    pub status: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<i64>,
    pub decision_note: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Create-appeal request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateAppealRequest {
    pub target_kind: String,
    pub target_id: String,
    #[serde(default)]
    pub report_id: Option<String>,
    pub reason: String,
}

/// Appeal decision request body (admin).
#[derive(Debug, Clone, Deserialize)]
pub struct DecideAppealRequest {
    pub approve: bool,
    #[serde(default)]
    pub note: String,
}

/// One recorded moderation action (audit trail listing).
#[derive(Debug, Clone, Serialize)]
pub struct ModerationActionView {
    pub id: String,
    pub report_id: Option<String>,
    pub moderator_id: String,
    pub moderator_name: String,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    pub note: String,
    pub created_at: i64,
}

/// Create-report request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateReportRequest {
    pub target_kind: String,
    pub target_id: String,
    pub category: String,
    #[serde(default)]
    pub details: String,
    /// Copyright intake (§2.19): required for `copyright`
    /// reports. A claim, not proof of ownership.
    #[serde(default)]
    pub claimant_name: Option<String>,
    #[serde(default)]
    pub claimant_contact: Option<String>,
    #[serde(default)]
    pub original_work: Option<String>,
    #[serde(default)]
    pub evidence_url: Option<String>,
}

/// Moderation action request body.
#[derive(Debug, Clone, Deserialize)]
pub struct ModerationActionRequest {
    /// `dismiss` | `restrict` | `unrestrict` | `remove` | `restore` |
    /// `suspend` | `unsuspend` (user targets).
    pub action: String,
    #[serde(default)]
    pub note: String,
}

/// One blocked user, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct BlockedUserView {
    pub user_id: String,
    pub name: String,
    pub blocked_at: i64,
}

fn trust_event(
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

/// Whether a block exists between two users, in either direction.
/// Used by the permission engine and interaction guards.
pub async fn is_blocked_pair(db: &Db, a: &str, b: &str) -> AppResult<bool> {
    if a == b {
        return Ok(false);
    }
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_blocks \
         WHERE (blocker_id = ? AND blocked_id = ?) \
            OR (blocker_id = ? AND blocked_id = ?))",
    )
    .bind(a)
    .bind(b)
    .bind(b)
    .bind(a)
    .fetch_one(db.pool())
    .await?;
    Ok(blocked)
}

/// All user ids blocked with the caller, either direction (feed /
/// search hiding).
pub async fn blocked_user_ids(
    db: &Db,
    actor: &Actor,
) -> AppResult<std::collections::HashSet<String>> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT blocked_id FROM user_blocks WHERE blocker_id = ? \
         UNION SELECT blocker_id FROM user_blocks WHERE blocked_id = ?",
    )
    .bind(&actor.user_id)
    .bind(&actor.user_id)
    .fetch_all(db.pool())
    .await?;
    Ok(ids.into_iter().collect())
}

/// Whether a user account is currently suspended (gap closure).
/// Suspended users cannot authenticate; their content is hidden
/// from other users but preserved.
pub async fn is_suspended(db: &Db, user_id: &str) -> AppResult<bool> {
    let suspended: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND suspended_at IS NOT NULL)",
    )
    .bind(user_id)
    .fetch_one(db.pool())
    .await?;
    Ok(suspended)
}

/// Whether the account has been deleted (anonymized, §2.22).
/// Deleted accounts cannot authenticate through any credential.
pub async fn is_deleted(db: &Db, user_id: &str) -> AppResult<bool> {
    let deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND deleted_at IS NOT NULL)",
    )
    .bind(user_id)
    .fetch_one(db.pool())
    .await?;
    Ok(deleted)
}

/// All currently suspended user ids (feed/search/profile hiding).
pub async fn suspended_user_ids(db: &Db) -> AppResult<std::collections::HashSet<String>> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM users WHERE suspended_at IS NOT NULL")
            .fetch_all(db.pool())
            .await?;
    Ok(ids.into_iter().collect())
}

/// Users whose presence is hidden from the caller: blocked either
/// direction, plus suspended accounts.
pub async fn hidden_user_ids(
    db: &Db,
    actor: &Actor,
) -> AppResult<std::collections::HashSet<String>> {
    let mut ids = blocked_user_ids(db, actor).await?;
    ids.extend(suspended_user_ids(db).await?);
    ids.remove(&actor.user_id);
    Ok(ids)
}

/// Block a user. Idempotent; self-blocking is invalid. Existing
/// follows/content are untouched — blocking hides and denies.
pub async fn block_user(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    user_id: &str,
) -> AppResult<()> {
    if user_id == actor.user_id {
        return Err(AppError::validation_failed("block.self"));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
        .bind(user_id)
        .fetch_one(db.pool())
        .await?;
    if !exists {
        return Err(AppError::NotFound);
    }
    let event = trust_event(actor, meta, "user.blocked", "user", user_id, json!({}));
    let mut tx = db.pool().begin().await?;
    let changed = sqlx::query(
        "INSERT OR IGNORE INTO user_blocks (blocker_id, blocked_id, created_at) \
         VALUES (?, ?, ?)",
    )
    .bind(&actor.user_id)
    .bind(user_id)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Unblock a user. Idempotent.
pub async fn unblock_user(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    user_id: &str,
) -> AppResult<()> {
    let event = trust_event(actor, meta, "user.unblocked", "user", user_id, json!({}));
    let mut tx = db.pool().begin().await?;
    let changed = sqlx::query("DELETE FROM user_blocks WHERE blocker_id = ? AND blocked_id = ?")
        .bind(&actor.user_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if changed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Users the caller has blocked (outgoing only, first page).
pub async fn list_blocks(db: &Db, actor: &Actor) -> AppResult<Vec<BlockedUserView>> {
    Ok(list_blocks_page(db, actor, None, None).await?.items)
}

/// Cursor-paginated blocked users (Wave 3, §2.18), newest first.
/// The cursor id is the blocked user id (the pair is the key).
pub async fn list_blocks_page(
    db: &Db,
    actor: &Actor,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<BlockedUserView>> {
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT b.blocked_id, u.display_name, b.created_at \
         FROM user_blocks b JOIN users u ON u.id = b.blocked_id \
         WHERE b.blocker_id = ",
    );
    qb.push_bind(actor.user_id.clone());
    if let Some(cursor) = &cursor {
        qb.push(" AND (b.created_at < ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" OR (b.created_at = ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" AND b.blocked_id < ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY b.created_at DESC, b.blocked_id DESC LIMIT ");
    qb.push_bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS);
    let rows: Vec<(String, String, i64)> = qb.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.2, row.0.clone()));
    Ok(Page {
        items: page
            .items
            .into_iter()
            .map(|(user_id, name, blocked_at)| BlockedUserView {
                user_id,
                name,
                blocked_at,
            })
            .collect(),
        next_page_token: page.next_page_token,
    })
}

/// Whether the report target exists. Existence only — reporting
/// content you cannot see is allowed (you may have seen it
/// elsewhere), but inventing targets is not.
async fn target_exists(db: &Db, target_kind: &str, target_id: &str) -> AppResult<bool> {
    let exists: bool = match target_kind {
        "file" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM files WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "folder" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM folders WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "library" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM libraries WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "user" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "post" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM posts WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "live_session" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM live_sessions WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "debate" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM debates WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "contribution" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contributions WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "post_comment" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM post_comments WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "comment" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comments WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "live_message" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM live_messages WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        "debate_argument" => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM debate_arguments WHERE id = ?)")
                .bind(target_id)
                .fetch_one(db.pool())
                .await?
        }
        _ => return Err(AppError::validation_failed("report.invalid_target_kind")),
    };
    Ok(exists)
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ReportRow {
    id: String,
    reporter_id: String,
    reporter_name: String,
    target_kind: String,
    target_id: String,
    category: String,
    details: String,
    status: String,
    resolved_by: Option<String>,
    resolved_at: Option<i64>,
    resolution_note: String,
    created_at: i64,
    updated_at: i64,
    claimant_name: Option<String>,
    claimant_contact: Option<String>,
    original_work: Option<String>,
    evidence_url: Option<String>,
}

// REPORT_SELECT is a compile-time constant; formatted variants
// are wrapped in AssertSqlSafe at the call site (same pattern as
// services/activity.rs).
const REPORT_SELECT: &str = "SELECT r.id, r.reporter_id, u.display_name AS reporter_name, \
    r.target_kind, r.target_id, r.category, r.details, r.status, r.resolved_by, \
    r.resolved_at, r.resolution_note, r.created_at, r.updated_at, \
    r.claimant_name, r.claimant_contact, r.original_work, r.evidence_url \
    FROM reports r JOIN users u ON u.id = r.reporter_id";

fn to_report_view(row: ReportRow) -> ReportView {
    ReportView {
        id: row.id,
        reporter_id: row.reporter_id,
        reporter_name: row.reporter_name,
        target_kind: row.target_kind,
        target_id: row.target_id,
        category: row.category,
        details: row.details,
        status: row.status,
        resolved_by: row.resolved_by,
        resolved_at: row.resolved_at,
        resolution_note: row.resolution_note,
        claimant_name: row.claimant_name,
        claimant_contact: row.claimant_contact,
        original_work: row.original_work,
        evidence_url: row.evidence_url,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// File a report. One open report per reporter per target:
/// re-reporting returns the existing open report unchanged.
pub async fn create_report(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreateReportRequest,
) -> AppResult<ReportView> {
    if !REPORT_CATEGORIES.contains(&req.category.as_str()) {
        return Err(AppError::validation_failed("report.invalid_category"));
    }
    let details = req.details.trim();
    if details.chars().count() > REPORT_DETAILS_MAX_CHARS {
        return Err(AppError::validation_failed("report.invalid_details"));
    }
    actor.require_authenticated()?;
    // Structured copyright intake (§2.19).
    let clean = |value: &Option<String>| -> AppResult<Option<String>> {
        match value {
            None => Ok(None),
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.chars().count() > COPYRIGHT_FIELD_MAX_CHARS {
                    return Err(AppError::validation_failed(
                        "report.invalid_copyright_field",
                    ));
                }
                Ok((!trimmed.is_empty()).then(|| trimmed.to_string()))
            }
        }
    };
    let claimant_name = clean(&req.claimant_name)?;
    let claimant_contact = clean(&req.claimant_contact)?;
    let original_work = clean(&req.original_work)?;
    let evidence_url = clean(&req.evidence_url)?;
    if req.category == "copyright"
        && (claimant_name.is_none() || claimant_contact.is_none() || original_work.is_none())
    {
        return Err(AppError::validation_failed(
            "report.copyright_fields_required",
        ));
    }
    if let Some(url) = &evidence_url
        && !(url.starts_with("https://") || url.starts_with("http://"))
    {
        return Err(AppError::validation_failed("report.invalid_evidence_url"));
    }
    if !target_exists(db, &req.target_kind, &req.target_id).await? {
        return Err(AppError::NotFound);
    }
    let sql = format!(
        "{REPORT_SELECT} WHERE r.reporter_id = ? AND r.target_kind = ? \
         AND r.target_id = ? AND r.status = 'open'"
    );
    let existing: Option<ReportRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(&actor.user_id)
        .bind(&req.target_kind)
        .bind(&req.target_id)
        .fetch_optional(db.pool())
        .await?;
    if let Some(existing) = existing {
        return Ok(to_report_view(existing));
    }
    let now = now_epoch_ms();
    let report_id = Id::new().to_string();
    let event = trust_event(
        actor,
        meta,
        "report.created",
        &req.target_kind,
        &req.target_id,
        json!({ "report_id": report_id, "category": req.category }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO reports (id, reporter_id, target_kind, target_id, category, \
         details, status, created_at, updated_at, claimant_name, claimant_contact, \
         original_work, evidence_url) \
         VALUES (?, ?, ?, ?, ?, ?, 'open', ?, ?, ?, ?, ?, ?)",
    )
    .bind(&report_id)
    .bind(&actor.user_id)
    .bind(&req.target_kind)
    .bind(&req.target_id)
    .bind(&req.category)
    .bind(details)
    .bind(now)
    .bind(now)
    .bind(&claimant_name)
    .bind(&claimant_contact)
    .bind(&original_work)
    .bind(&evidence_url)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    let row: ReportRow = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("{REPORT_SELECT} WHERE r.id = ?").as_str(),
    ))
    .bind(&report_id)
    .fetch_one(db.pool())
    .await?;
    Ok(to_report_view(row))
}

/// The caller's own reports, newest first.
pub async fn list_my_reports(db: &Db, actor: &Actor, limit: i64) -> AppResult<Vec<ReportView>> {
    Ok(list_my_reports_page(db, actor, None, limit).await?.items)
}

/// Cursor-paginated own reports (B-08), newest first.
pub async fn list_my_reports_page(
    db: &Db,
    actor: &Actor,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<ReportView>> {
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(format!("{REPORT_SELECT} WHERE r.reporter_id = "));
    query.push_bind(actor.user_id.clone());
    if let Some(cursor) = &cursor {
        query.push(" AND (r.created_at < ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (r.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND r.id < ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY r.created_at DESC, r.id DESC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    let rows: Vec<ReportRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_report_view).collect(),
        next_page_token: page.next_page_token,
    })
}

pub async fn list_reports(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    limit: i64,
) -> AppResult<Vec<ReportView>> {
    Ok(list_reports_page(db, actor, status, None, limit)
        .await?
        .items)
}

/// Cursor-paginated moderation queue (admin only, B-08), oldest
/// first so the queue is worked in arrival order.
pub async fn list_reports_page(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<ReportView>> {
    if !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    if let Some(status) = status
        && !matches!(status, "open" | "dismissed" | "actioned")
    {
        return Err(AppError::validation_failed("report.invalid_status"));
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(format!("{REPORT_SELECT} WHERE 1 = 1"));
    if let Some(status) = status {
        query.push(" AND r.status = ");
        query.push_bind(status.to_string());
    }
    if let Some(cursor) = &cursor {
        query.push(" AND (r.created_at > ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (r.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND r.id > ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY r.created_at ASC, r.id ASC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    let rows: Vec<ReportRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_report_view).collect(),
        next_page_token: page.next_page_token,
    })
}

/// The user who owns/authored a moderation target, for outcome
/// notifications and appeal eligibility.
pub(crate) async fn target_owner_id(
    db: &Db,
    target_kind: &str,
    target_id: &str,
) -> AppResult<Option<String>> {
    let sql = match target_kind {
        "file" => "SELECT owner_id FROM files WHERE id = ?",
        "folder" => "SELECT owner_id FROM folders WHERE id = ?",
        "library" => "SELECT owner_id FROM libraries WHERE id = ?",
        "user" => "SELECT id FROM users WHERE id = ?",
        "post" => "SELECT author_id FROM posts WHERE id = ?",
        "live_session" => "SELECT host_id FROM live_sessions WHERE id = ?",
        "debate" => "SELECT creator_id FROM debates WHERE id = ?",
        "contribution" => "SELECT author_id FROM contributions WHERE id = ?",
        "post_comment" => "SELECT author_id FROM post_comments WHERE id = ?",
        "comment" => "SELECT author_id FROM comments WHERE id = ?",
        "live_message" => "SELECT author_id FROM live_messages WHERE id = ?",
        "debate_argument" => "SELECT author_id FROM debate_arguments WHERE id = ?",
        _ => return Ok(None),
    };
    let owner: Option<String> = sqlx::query_scalar(sql)
        .bind(target_id)
        .fetch_optional(db.pool())
        .await?;
    Ok(owner)
}

/// Apply a moderation action to a target inside the caller's
/// transaction. Restrict = blocked state (engine/visibility deny
/// non-admins immediately); remove = soft delete / removed
/// status; restore reverses remove+restrict; suspend/unsuspend act
/// on user accounts (sessions revoked, content hidden, nothing
/// deleted). Admins cannot be suspended.
async fn apply_action(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    actor_id: &str,
    action: &str,
    target_kind: &str,
    target_id: &str,
    note: &str,
    now: i64,
) -> AppResult<()> {
    match (action, target_kind) {
        ("dismiss", _) => Ok(()),
        ("restrict", "file") => {
            sqlx::query("UPDATE files SET is_blocked = 1, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restrict", "folder") => {
            sqlx::query("UPDATE folders SET is_blocked = 1, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restrict", "library") => {
            sqlx::query("UPDATE libraries SET is_blocked = 1, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "file") => {
            sqlx::query("UPDATE files SET is_blocked = 0, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "folder") => {
            sqlx::query("UPDATE folders SET is_blocked = 0, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "library") => {
            sqlx::query("UPDATE libraries SET is_blocked = 0, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("remove", "file") => {
            sqlx::query(
                "UPDATE files SET is_deleted = 1, is_blocked = 1, updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("remove", "folder") => {
            sqlx::query(
                "UPDATE folders SET is_deleted = 1, is_blocked = 1, updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("remove", "library") => {
            // Libraries have no soft delete; removal is the blocked
            // state (admin-only visibility, no derived access).
            sqlx::query("UPDATE libraries SET is_blocked = 1, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("remove", "post") => {
            sqlx::query("UPDATE posts SET deleted_at = ?, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("remove", "live_session") => {
            sqlx::query("UPDATE live_sessions SET deleted_at = ?, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("remove", "debate") => {
            sqlx::query("UPDATE debates SET deleted_at = ?, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("remove", "contribution") => {
            sqlx::query("UPDATE contributions SET status = 'removed', updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restore", "file") => {
            sqlx::query(
                "UPDATE files SET is_deleted = 0, is_blocked = 0, updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("restore", "folder") => {
            sqlx::query(
                "UPDATE folders SET is_deleted = 0, is_blocked = 0, updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("restore", "library") => {
            sqlx::query("UPDATE libraries SET is_blocked = 0, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restore", "post") => {
            sqlx::query("UPDATE posts SET deleted_at = NULL, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restore", "live_session") => {
            sqlx::query("UPDATE live_sessions SET deleted_at = NULL, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restore", "debate") => {
            sqlx::query("UPDATE debates SET deleted_at = NULL, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restore", "contribution") => {
            sqlx::query(
                "UPDATE contributions SET status = 'published', deleted_at = NULL, \
                 updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("restrict", "post_comment") | ("remove", "post_comment") => {
            sqlx::query("UPDATE post_comments SET deleted_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "post_comment") | ("restore", "post_comment") => {
            sqlx::query("UPDATE post_comments SET deleted_at = NULL WHERE id = ?")
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restrict", "comment") | ("remove", "comment") => {
            sqlx::query("UPDATE comments SET deleted_at = ?, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "comment") | ("restore", "comment") => {
            sqlx::query("UPDATE comments SET deleted_at = NULL, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restrict", "live_message") | ("remove", "live_message") => {
            sqlx::query("UPDATE live_messages SET deleted_at = ? WHERE id = ?")
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "live_message") | ("restore", "live_message") => {
            sqlx::query("UPDATE live_messages SET deleted_at = NULL WHERE id = ?")
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("restrict", "debate_argument") | ("remove", "debate_argument") => {
            sqlx::query("UPDATE debate_arguments SET deleted_at = ?, updated_at = ? WHERE id = ?")
                .bind(now)
                .bind(now)
                .bind(target_id)
                .execute(&mut **tx)
                .await?;
            Ok(())
        }
        ("unrestrict", "debate_argument") | ("restore", "debate_argument") => {
            sqlx::query(
                "UPDATE debate_arguments SET deleted_at = NULL, updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("suspend", "user") => {
            if target_id == actor_id {
                return Err(AppError::validation_failed(
                    "moderation.cannot_suspend_self",
                ));
            }
            let role: Option<String> = sqlx::query_scalar("SELECT role FROM users WHERE id = ?")
                .bind(target_id)
                .fetch_optional(&mut **tx)
                .await?;
            match role.as_deref() {
                None => return Err(AppError::NotFound),
                Some("admin") => {
                    return Err(AppError::validation_failed(
                        "moderation.cannot_suspend_admin",
                    ));
                }
                _ => {}
            }
            sqlx::query(
                "UPDATE users SET suspended_at = ?, suspended_by = ?, suspension_reason = ?, updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(actor_id)
            .bind(note)
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            // Revoke live web sessions immediately; API JWT / API key
            // authentication re-checks the flag on every request.
            sqlx::query(
                "UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?;
            Ok(())
        }
        ("unsuspend", "user") => {
            let updated = sqlx::query(
                "UPDATE users SET suspended_at = NULL, suspended_by = NULL, suspension_reason = '', updated_at = ? WHERE id = ?",
            )
            .bind(now)
            .bind(target_id)
            .execute(&mut **tx)
            .await?
            .rows_affected();
            if updated == 0 {
                return Err(AppError::NotFound);
            }
            Ok(())
        }
        _ => Err(AppError::validation_failed("moderation.unsupported_action")),
    }
}

/// Act on a report (admin only): apply the action to its target,
/// resolve the report, and record the moderation action + audit
/// event in one transaction.
pub async fn act_on_report(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    report_id: &str,
    req: &ModerationActionRequest,
) -> AppResult<ReportView> {
    if !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    if !MODERATION_ACTIONS.contains(&req.action.as_str()) {
        return Err(AppError::validation_failed("moderation.invalid_action"));
    }
    let note = req.note.trim();
    if note.chars().count() > REPORT_DETAILS_MAX_CHARS {
        return Err(AppError::validation_failed("moderation.invalid_note"));
    }
    let report: ReportRow = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("{REPORT_SELECT} WHERE r.id = ?").as_str(),
    ))
    .bind(report_id)
    .fetch_optional(db.pool())
    .await?
    .ok_or(AppError::NotFound)?;
    let now = now_epoch_ms();
    let new_status = if req.action == "dismiss" {
        "dismissed"
    } else {
        "actioned"
    };
    let event = trust_event(
        actor,
        meta,
        match req.action.as_str() {
            "suspend" => "admin.user_suspended",
            "unsuspend" => "admin.user_unsuspended",
            _ => "moderation.action",
        },
        &report.target_kind,
        &report.target_id,
        json!({ "report_id": report.id, "action": req.action }),
    );
    // Resolve the affected owner before opening the transaction:
    // a pool query inside an open write transaction can deadlock
    // on SQLite's single-writer lock.
    let affected_owner = target_owner_id(db, &report.target_kind, &report.target_id).await?;
    let mut tx = db.pool().begin().await?;
    apply_action(
        &mut tx,
        &actor.user_id,
        &req.action,
        &report.target_kind,
        &report.target_id,
        note,
        now,
    )
    .await?;
    sqlx::query(
        "INSERT INTO moderation_actions (id, report_id, moderator_id, action, \
         target_kind, target_id, note, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Id::new().to_string())
    .bind(&report.id)
    .bind(&actor.user_id)
    .bind(&req.action)
    .bind(&report.target_kind)
    .bind(&report.target_id)
    .bind(note)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE reports SET status = ?, resolved_by = ?, resolved_at = ?, \
         resolution_note = ?, updated_at = ? WHERE id = ?",
    )
    .bind(new_status)
    .bind(&actor.user_id)
    .bind(now)
    .bind(note)
    .bind(now)
    .bind(&report.id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    // Outcome notifications (B-09): reporter + affected owner.
    // No report details or claimant data are included.
    let mut recipients = vec![report.reporter_id.clone()];
    if let Some(owner_id) = affected_owner
        && !recipients.contains(&owner_id)
    {
        recipients.push(owner_id);
    }
    for recipient in recipients {
        super::notifications::notify_social(
            &mut tx,
            &recipient,
            &actor.user_id,
            super::notifications::NotificationKind::ModerationOutcome,
            "report",
            &report.id,
        )
        .await?;
    }
    tx.commit().await?;
    let row: ReportRow = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("{REPORT_SELECT} WHERE r.id = ?").as_str(),
    ))
    .bind(&report.id)
    .fetch_one(db.pool())
    .await?;
    Ok(to_report_view(row))
}

/// Direct moderation action without a report (admin only), e.g.
/// restricting content found proactively. Same recording.
pub async fn moderate_target(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    target_kind: &str,
    target_id: &str,
    req: &ModerationActionRequest,
) -> AppResult<()> {
    if !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    if !MODERATION_ACTIONS.contains(&req.action.as_str()) || req.action == "dismiss" {
        return Err(AppError::validation_failed("moderation.invalid_action"));
    }
    if !target_exists(db, target_kind, target_id).await? {
        return Err(AppError::NotFound);
    }
    let note = req.note.trim();
    if note.chars().count() > REPORT_DETAILS_MAX_CHARS {
        return Err(AppError::validation_failed("moderation.invalid_note"));
    }
    let now = now_epoch_ms();
    let event = trust_event(
        actor,
        meta,
        match req.action.as_str() {
            "suspend" => "admin.user_suspended",
            "unsuspend" => "admin.user_unsuspended",
            _ => "moderation.action",
        },
        target_kind,
        target_id,
        json!({ "action": req.action }),
    );
    let affected_owner = target_owner_id(db, target_kind, target_id).await?;
    let mut tx = db.pool().begin().await?;
    apply_action(
        &mut tx,
        &actor.user_id,
        &req.action,
        target_kind,
        target_id,
        note,
        now,
    )
    .await?;
    sqlx::query(
        "INSERT INTO moderation_actions (id, report_id, moderator_id, action, \
         target_kind, target_id, note, created_at) \
         VALUES (?, NULL, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Id::new().to_string())
    .bind(&actor.user_id)
    .bind(&req.action)
    .bind(target_kind)
    .bind(target_id)
    .bind(note)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    if let Some(owner_id) = affected_owner {
        super::notifications::notify_social(
            &mut tx,
            &owner_id,
            &actor.user_id,
            super::notifications::NotificationKind::ModerationOutcome,
            target_kind,
            target_id,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Appeals + moderation audit listing (§2.19)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
struct AppealRow {
    id: String,
    appellant_id: String,
    appellant_name: String,
    appellant_avatar_hash: Option<String>,
    report_id: Option<String>,
    target_kind: String,
    target_id: String,
    reason: String,
    status: String,
    decided_by: Option<String>,
    decided_at: Option<i64>,
    decision_note: String,
    created_at: i64,
    updated_at: i64,
}

const APPEAL_SELECT: &str = "SELECT a.id, a.appellant_id, u.display_name AS appellant_name, \
    u.avatar_blob_hash AS appellant_avatar_hash, a.report_id, a.target_kind, \
    a.target_id, a.reason, a.status, a.decided_by, a.decided_at, \
    a.decision_note, a.created_at, a.updated_at \
    FROM moderation_appeals a JOIN users u ON u.id = a.appellant_id";

fn to_appeal_view(row: AppealRow) -> AppealView {
    AppealView {
        appellant_avatar_url: super::avatar_url(
            &row.appellant_id,
            row.appellant_avatar_hash.as_deref(),
        ),
        id: row.id,
        appellant_id: row.appellant_id,
        appellant_name: row.appellant_name,
        report_id: row.report_id,
        target_kind: row.target_kind,
        target_id: row.target_id,
        reason: row.reason,
        status: row.status,
        decided_by: row.decided_by,
        decided_at: row.decided_at,
        decision_note: row.decision_note,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// File an appeal against a moderation outcome. Only the affected
/// owner/author (or the suspended user) may appeal; one open
/// appeal per appellant per target.
pub async fn create_appeal(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreateAppealRequest,
) -> AppResult<AppealView> {
    actor.require_authenticated()?;
    if !REPORT_TARGET_KINDS.contains(&req.target_kind.as_str()) {
        return Err(AppError::validation_failed("report.invalid_target_kind"));
    }
    let reason = req.reason.trim();
    if reason.is_empty() || reason.chars().count() > REPORT_DETAILS_MAX_CHARS {
        return Err(AppError::validation_failed("appeal.invalid_reason"));
    }
    if !target_exists(db, &req.target_kind, &req.target_id).await? {
        return Err(AppError::NotFound);
    }
    let owner_id = target_owner_id(db, &req.target_kind, &req.target_id).await?;
    if owner_id.as_deref() != Some(actor.user_id.as_str()) {
        return Err(AppError::Forbidden);
    }
    if let Some(report_id) = &req.report_id {
        let matches: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM reports WHERE id = ? AND target_kind = ? AND target_id = ?)",
        )
        .bind(report_id)
        .bind(&req.target_kind)
        .bind(&req.target_id)
        .fetch_one(db.pool())
        .await?;
        if !matches {
            return Err(AppError::validation_failed("appeal.invalid_report"));
        }
    }
    let existing: Option<AppealRow> = sqlx::query_as(sqlx::AssertSqlSafe(
        format!(
            "{APPEAL_SELECT} WHERE a.appellant_id = ? AND a.target_kind = ? \
             AND a.target_id = ? AND a.status = 'open'"
        )
        .as_str(),
    ))
    .bind(&actor.user_id)
    .bind(&req.target_kind)
    .bind(&req.target_id)
    .fetch_optional(db.pool())
    .await?;
    if let Some(existing) = existing {
        return Ok(to_appeal_view(existing));
    }
    let now = now_epoch_ms();
    let appeal_id = Id::new().to_string();
    let event = trust_event(
        actor,
        meta,
        "moderation.appeal_created",
        &req.target_kind,
        &req.target_id,
        json!({ "appeal_id": appeal_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO moderation_appeals (id, appellant_id, report_id, target_kind, \
         target_id, reason, status, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, 'open', ?, ?)",
    )
    .bind(&appeal_id)
    .bind(&actor.user_id)
    .bind(&req.report_id)
    .bind(&req.target_kind)
    .bind(&req.target_id)
    .bind(reason)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    let row: AppealRow = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("{APPEAL_SELECT} WHERE a.id = ?").as_str(),
    ))
    .bind(&appeal_id)
    .fetch_one(db.pool())
    .await?;
    Ok(to_appeal_view(row))
}

/// The caller's own appeals, newest first (cursor-paginated).
pub async fn list_my_appeals_page(
    db: &Db,
    actor: &Actor,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<AppealView>> {
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(format!("{APPEAL_SELECT} WHERE a.appellant_id = "));
    query.push_bind(actor.user_id.clone());
    if let Some(cursor) = &cursor {
        query.push(" AND (a.created_at < ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (a.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND a.id < ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY a.created_at DESC, a.id DESC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    let rows: Vec<AppealRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_appeal_view).collect(),
        next_page_token: page.next_page_token,
    })
}

/// Appeal queue (admin only), oldest open first by default.
pub async fn list_appeals_page(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<AppealView>> {
    if !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    if let Some(status) = status
        && !matches!(status, "open" | "approved" | "rejected")
    {
        return Err(AppError::validation_failed("appeal.invalid_status"));
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(format!("{APPEAL_SELECT} WHERE 1 = 1"));
    if let Some(status) = status {
        query.push(" AND a.status = ");
        query.push_bind(status.to_string());
    }
    if let Some(cursor) = &cursor {
        query.push(" AND (a.created_at > ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (a.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND a.id > ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY a.created_at ASC, a.id ASC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    let rows: Vec<AppealRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_appeal_view).collect(),
        next_page_token: page.next_page_token,
    })
}

/// Decide an appeal (admin only). Approval reverses the latest
/// reversible moderation action on the target (remove→restore,
/// restrict→unrestrict, suspend→unsuspend); when no reversible
/// action exists the decision is still recorded and a moderator
/// acts explicitly. The appellant is notified either way.
pub async fn decide_appeal(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    appeal_id: &str,
    req: &DecideAppealRequest,
) -> AppResult<AppealView> {
    if !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    let note = req.note.trim();
    if note.chars().count() > REPORT_DETAILS_MAX_CHARS {
        return Err(AppError::validation_failed("moderation.invalid_note"));
    }
    let appeal: AppealRow = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("{APPEAL_SELECT} WHERE a.id = ?").as_str(),
    ))
    .bind(appeal_id)
    .fetch_optional(db.pool())
    .await?
    .ok_or(AppError::NotFound)?;
    if appeal.status != "open" {
        return Err(AppError::validation_failed("appeal.already_decided"));
    }
    let now = now_epoch_ms();
    let status = if req.approve { "approved" } else { "rejected" };
    let action = if req.approve {
        APPEAL_ACTIONS[0]
    } else {
        APPEAL_ACTIONS[1]
    };
    let event = trust_event(
        actor,
        meta,
        "moderation.appeal_decided",
        &appeal.target_kind,
        &appeal.target_id,
        json!({ "appeal_id": appeal.id, "decision": status }),
    );
    let mut tx = db.pool().begin().await?;
    if req.approve {
        let latest: Option<String> = sqlx::query_scalar(
            "SELECT action FROM moderation_actions \
             WHERE target_kind = ? AND target_id = ? \
               AND action IN ('remove', 'restrict', 'suspend') \
             ORDER BY created_at DESC, id DESC LIMIT 1",
        )
        .bind(&appeal.target_kind)
        .bind(&appeal.target_id)
        .fetch_optional(&mut *tx)
        .await?;
        let reversal = match latest.as_deref() {
            Some("remove") => Some("restore"),
            Some("restrict") => Some("unrestrict"),
            Some("suspend") => Some("unsuspend"),
            _ => None,
        };
        if let Some(reversal) = reversal {
            apply_action(
                &mut tx,
                &actor.user_id,
                reversal,
                &appeal.target_kind,
                &appeal.target_id,
                note,
                now,
            )
            .await?;
        }
    }
    sqlx::query(
        "UPDATE moderation_appeals SET status = ?, decided_by = ?, decided_at = ?, \
         decision_note = ?, updated_at = ? WHERE id = ? AND status = 'open'",
    )
    .bind(status)
    .bind(&actor.user_id)
    .bind(now)
    .bind(note)
    .bind(now)
    .bind(appeal_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO moderation_actions (id, report_id, moderator_id, action, \
         target_kind, target_id, note, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Id::new().to_string())
    .bind(&appeal.report_id)
    .bind(&actor.user_id)
    .bind(action)
    .bind(&appeal.target_kind)
    .bind(&appeal.target_id)
    .bind(note)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    super::notifications::notify_social(
        &mut tx,
        &appeal.appellant_id,
        &actor.user_id,
        super::notifications::NotificationKind::ModerationAppeal,
        "appeal",
        &appeal.id,
    )
    .await?;
    tx.commit().await?;
    let row: AppealRow = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("{APPEAL_SELECT} WHERE a.id = ?").as_str(),
    ))
    .bind(appeal_id)
    .fetch_one(db.pool())
    .await?;
    Ok(to_appeal_view(row))
}

/// Moderation audit trail (admin only), newest first,
/// cursor-paginated, filterable by target/moderator/action.
#[allow(clippy::too_many_arguments)]
pub async fn list_moderation_actions_page(
    db: &Db,
    actor: &Actor,
    target_kind: Option<&str>,
    target_id: Option<&str>,
    moderator_id: Option<&str>,
    action: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<ModerationActionView>> {
    if !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(
        "SELECT ma.id, ma.report_id, ma.moderator_id, u.display_name, ma.action, \
         ma.target_kind, ma.target_id, ma.note, ma.created_at \
         FROM moderation_actions ma JOIN users u ON u.id = ma.moderator_id WHERE 1 = 1",
    );
    if let Some(kind) = target_kind {
        query.push(" AND ma.target_kind = ");
        query.push_bind(kind.to_string());
    }
    if let Some(id) = target_id {
        query.push(" AND ma.target_id = ");
        query.push_bind(id.to_string());
    }
    if let Some(id) = moderator_id {
        query.push(" AND ma.moderator_id = ");
        query.push_bind(id.to_string());
    }
    if let Some(action) = action {
        query.push(" AND ma.action = ");
        query.push_bind(action.to_string());
    }
    if let Some(cursor) = &cursor {
        query.push(" AND (ma.created_at < ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (ma.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND ma.id < ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY ma.created_at DESC, ma.id DESC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        String,
        Option<String>,
        String,
        String,
        String,
        String,
        String,
        String,
        i64,
    )> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.8, row.0.clone()));
    Ok(Page {
        items: page
            .items
            .into_iter()
            .map(
                |(
                    id,
                    report_id,
                    moderator_id,
                    moderator_name,
                    action,
                    target_kind,
                    target_id,
                    note,
                    created_at,
                )| {
                    ModerationActionView {
                        id,
                        report_id,
                        moderator_id,
                        moderator_name,
                        action,
                        target_kind,
                        target_id,
                        note,
                        created_at,
                    }
                },
            )
            .collect(),
        next_page_token: page.next_page_token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{self, Capability};
    use crate::services::libraries::{
        AddContentRequest, CreateLibraryRequest, add_content, create_library, get_library,
        join_library,
    };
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

    async fn seed_file(db: &Db, owner: &str, file_id: &str, mode: &str) {
        let root = format!("root-{owner}");
        sqlx::query(
            "INSERT OR IGNORE INTO folders (id, parent_id, owner_id, name, version, is_deleted, created_at, updated_at) \
             VALUES (?, NULL, ?, 'Drive', 1, 0, 0, 0)",
        )
        .bind(&root)
        .bind(owner)
        .execute(db.pool())
        .await
        .expect("seed root");
        sqlx::query(
            "INSERT INTO files (id, folder_id, owner_id, name, category, is_deleted, sharing_mode, created_at, updated_at) \
             VALUES (?, ?, ?, 'book.pdf', 'other', 0, ?, 0, 0)",
        )
        .bind(file_id)
        .bind(&root)
        .bind(owner)
        .bind(mode)
        .execute(db.pool())
        .await
        .expect("seed file");
    }

    #[tokio::test]
    async fn report_moderation_restrict_remove_restore() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "reporter-1").await;
        seed_user(&db, "admin-1").await;
        seed_file(&db, "owner-1", "file-1", "public").await;
        let owner = Actor::new("owner-1", false);
        let reporter = Actor::new("reporter-1", false);
        let admin = Actor::new("admin-1", true);
        let meta = RequestMeta::default();

        let report = create_report(
            &db,
            &reporter,
            &meta,
            &CreateReportRequest {
                target_kind: "file".to_string(),
                target_id: "file-1".to_string(),
                category: "copyright".to_string(),
                details: "My book, uploaded without permission.".to_string(),
                claimant_name: Some("Rights Holder".to_string()),
                claimant_contact: Some("rights@example.com".to_string()),
                original_work: Some("My Book (2020)".to_string()),
                evidence_url: Some("https://example.com/book".to_string()),
            },
        )
        .await
        .expect("report");
        // Duplicate open report returns the same row.
        let again = create_report(
            &db,
            &reporter,
            &meta,
            &CreateReportRequest {
                target_kind: "file".to_string(),
                target_id: "file-1".to_string(),
                category: "copyright".to_string(),
                details: String::new(),
                claimant_name: Some("Rights Holder".to_string()),
                claimant_contact: Some("rights@example.com".to_string()),
                original_work: Some("My Book (2020)".to_string()),
                evidence_url: None,
            },
        )
        .await
        .expect("re-report");
        assert_eq!(again.id, report.id);

        // Non-admins cannot work the queue.
        assert!(
            list_reports(&db, &reporter, Some("open"), 50)
                .await
                .is_err()
        );
        let queue = list_reports(&db, &admin, Some("open"), 50)
            .await
            .expect("queue");
        assert_eq!(queue.len(), 1);

        // Restrict: engine denies everyone but admins, owner too,
        // immediately.
        let resolved = act_on_report(
            &db,
            &admin,
            &meta,
            &report.id,
            &ModerationActionRequest {
                action: "restrict".to_string(),
                note: "Pending rights review".to_string(),
            },
        )
        .await
        .expect("restrict");
        assert_eq!(resolved.status, "actioned");
        for actor in [&owner, &reporter] {
            assert!(
                !permissions::can(&db, Some(actor), "file", "file-1", Capability::Read)
                    .await
                    .expect("read check"),
                "restricted file denied for {}",
                actor.user_id
            );
        }
        assert!(
            permissions::can(&db, Some(&admin), "file", "file-1", Capability::Read)
                .await
                .expect("admin read")
        );
        // Batched path agrees.
        let readable = permissions::readable_nodes(
            &db,
            &reporter,
            &[("file".to_string(), "file-1".to_string())],
        )
        .await
        .expect("batch");
        assert!(readable.is_empty());

        // Restore brings it back; action trail is recorded.
        moderate_target(
            &db,
            &admin,
            &meta,
            "file",
            "file-1",
            &ModerationActionRequest {
                action: "restore".to_string(),
                note: "Rights verified".to_string(),
            },
        )
        .await
        .expect("restore");
        assert!(
            permissions::can(&db, Some(&reporter), "file", "file-1", Capability::Read)
                .await
                .expect("read after restore")
        );
        let actions: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM moderation_actions ORDER BY created_at ASC, id ASC",
        )
        .fetch_all(db.pool())
        .await
        .expect("actions");
        assert_eq!(actions.len(), 2);
    }

    #[tokio::test]
    async fn blocked_library_grants_nothing() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "member-1").await;
        seed_user(&db, "admin-1").await;
        seed_file(&db, "owner-1", "file-1", "selected").await;
        let owner = Actor::new("owner-1", false);
        let member = Actor::new("member-1", false);
        let admin = Actor::new("admin-1", true);
        let meta = RequestMeta::default();

        let library = create_library(
            &db,
            &owner,
            &meta,
            &CreateLibraryRequest {
                name: "History".to_string(),
                description: String::new(),
                visibility: None,
                membership_policy: None,
            },
        )
        .await
        .expect("library");
        add_content(
            &db,
            &owner,
            &meta,
            &library.id,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-1".to_string(),
                section_id: None,
            },
        )
        .await
        .expect("add content");
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("join");
        assert!(
            permissions::can(&db, Some(&member), "file", "file-1", Capability::Read)
                .await
                .expect("member read")
        );

        moderate_target(
            &db,
            &admin,
            &meta,
            "library",
            &library.id,
            &ModerationActionRequest {
                action: "restrict".to_string(),
                note: String::new(),
            },
        )
        .await
        .expect("restrict library");
        // Library invisible to member and owner; derived read gone.
        assert!(get_library(&db, &member, &library.id).await.is_err());
        assert!(get_library(&db, &owner, &library.id).await.is_err());
        assert!(get_library(&db, &admin, &library.id).await.is_ok());
        assert!(
            !permissions::can(&db, Some(&member), "file", "file-1", Capability::Read)
                .await
                .expect("member read after restrict"),
            "blocked library must not grant derived access"
        );
        let readable = permissions::readable_nodes(
            &db,
            &member,
            &[("file".to_string(), "file-1".to_string())],
        )
        .await
        .expect("batch");
        assert!(readable.is_empty(), "batched path agrees");
    }

    #[tokio::test]
    async fn user_blocking_denies_content_both_ways() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        seed_user(&db, "bob").await;
        seed_file(&db, "alice", "file-alice", "public").await;
        seed_file(&db, "bob", "file-bob", "public").await;
        let alice = Actor::new("alice", false);
        let bob = Actor::new("bob", false);
        let meta = RequestMeta::default();

        assert!(
            permissions::can(&db, Some(&bob), "file", "file-alice", Capability::Read)
                .await
                .expect("before block")
        );
        block_user(&db, &alice, &meta, "bob").await.expect("block");
        // Both directions denied, public mode included.
        assert!(
            !permissions::can(&db, Some(&bob), "file", "file-alice", Capability::Read)
                .await
                .expect("bob reads alice")
        );
        assert!(
            !permissions::can(&db, Some(&alice), "file", "file-bob", Capability::Read)
                .await
                .expect("alice reads bob")
        );
        // Owner access to own content unaffected.
        assert!(
            permissions::can(&db, Some(&alice), "file", "file-alice", Capability::Read)
                .await
                .expect("own file")
        );
        let readable = permissions::readable_nodes(
            &db,
            &bob,
            &[("file".to_string(), "file-alice".to_string())],
        )
        .await
        .expect("batch");
        assert!(readable.is_empty(), "batched path agrees");

        unblock_user(&db, &alice, &meta, "bob")
            .await
            .expect("unblock");
        assert!(
            permissions::can(&db, Some(&bob), "file", "file-alice", Capability::Read)
                .await
                .expect("after unblock")
        );
        assert!(block_user(&db, &alice, &meta, "alice").await.is_err());
    }
    #[tokio::test]
    async fn suspension_hides_content_and_restores() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "viewer-1").await;
        seed_user(&db, "admin-1").await;
        seed_file(&db, "owner-1", "file-1", "public").await;
        let viewer = Actor::new("viewer-1", false);
        let admin = Actor::new("admin-1", true);
        let meta = RequestMeta::default();
        assert!(
            permissions::can(&db, Some(&viewer), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        // Non-admin cannot suspend; admin cannot suspend self/admins.
        assert!(
            moderate_target(
                &db,
                &viewer,
                &meta,
                "user",
                "owner-1",
                &ModerationActionRequest {
                    action: "suspend".to_string(),
                    note: String::new()
                },
            )
            .await
            .is_err()
        );
        moderate_target(
            &db,
            &admin,
            &meta,
            "user",
            "owner-1",
            &ModerationActionRequest {
                action: "suspend".to_string(),
                note: "spam".to_string(),
            },
        )
        .await
        .expect("suspend");
        assert!(is_suspended(&db, "owner-1").await.expect("flag"));
        // Content hidden from viewer (single + batched), visible to admin.
        assert!(
            !permissions::can(&db, Some(&viewer), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        let readable = permissions::readable_nodes(
            &db,
            &viewer,
            &[("file".to_string(), "file-1".to_string())],
        )
        .await
        .expect("readable");
        assert!(readable.is_empty());
        assert!(
            permissions::can(&db, Some(&admin), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        // Profile hidden from others.
        assert!(
            crate::services::social::get_profile(&db, &viewer, "owner-1")
                .await
                .is_err()
        );
        // Unsuspend restores everything; nothing was deleted.
        moderate_target(
            &db,
            &admin,
            &meta,
            "user",
            "owner-1",
            &ModerationActionRequest {
                action: "unsuspend".to_string(),
                note: String::new(),
            },
        )
        .await
        .expect("unsuspend");
        assert!(
            permissions::can(&db, Some(&viewer), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
    }

    #[tokio::test]
    async fn copyright_intake_validation_and_appeal_lifecycle() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "reporter-1").await;
        seed_user(&db, "admin-1").await;
        seed_file(&db, "owner-1", "file-1", "public").await;
        let owner = Actor::new("owner-1", false);
        let reporter = Actor::new("reporter-1", false);
        let admin = Actor::new("admin-1", true);
        let meta = RequestMeta::default();

        // Copyright reports require the structured intake fields.
        assert!(
            create_report(
                &db,
                &reporter,
                &meta,
                &CreateReportRequest {
                    target_kind: "file".to_string(),
                    target_id: "file-1".to_string(),
                    category: "copyright".to_string(),
                    details: String::new(),
                    claimant_name: None,
                    claimant_contact: None,
                    original_work: None,
                    evidence_url: None,
                },
            )
            .await
            .is_err()
        );
        let report = create_report(
            &db,
            &reporter,
            &meta,
            &CreateReportRequest {
                target_kind: "file".to_string(),
                target_id: "file-1".to_string(),
                category: "copyright".to_string(),
                details: String::new(),
                claimant_name: Some("Holder".to_string()),
                claimant_contact: Some("holder@example.com".to_string()),
                original_work: Some("Work".to_string()),
                evidence_url: None,
            },
        )
        .await
        .expect("copyright report");
        act_on_report(
            &db,
            &admin,
            &meta,
            &report.id,
            &ModerationActionRequest {
                action: "remove".to_string(),
                note: String::new(),
            },
        )
        .await
        .expect("remove");

        // Only the affected owner may appeal; duplicate open appeal
        // returns the same row; approval reverses the removal.
        assert!(
            create_appeal(
                &db,
                &reporter,
                &meta,
                &CreateAppealRequest {
                    report_id: Some(report.id.clone()),
                    target_kind: "file".to_string(),
                    target_id: "file-1".to_string(),
                    reason: "not mine to appeal".to_string(),
                },
            )
            .await
            .is_err()
        );
        let appeal = create_appeal(
            &db,
            &owner,
            &meta,
            &CreateAppealRequest {
                report_id: Some(report.id.clone()),
                target_kind: "file".to_string(),
                target_id: "file-1".to_string(),
                reason: "I hold the rights.".to_string(),
            },
        )
        .await
        .expect("appeal");
        let again = create_appeal(
            &db,
            &owner,
            &meta,
            &CreateAppealRequest {
                report_id: Some(report.id.clone()),
                target_kind: "file".to_string(),
                target_id: "file-1".to_string(),
                reason: "duplicate".to_string(),
            },
        )
        .await
        .expect("duplicate appeal");
        assert_eq!(again.id, appeal.id);
        let decided = decide_appeal(
            &db,
            &admin,
            &meta,
            &appeal.id,
            &DecideAppealRequest {
                approve: true,
                note: "verified".to_string(),
            },
        )
        .await
        .expect("decide appeal");
        assert_eq!(decided.status, "approved");
        let blocked: i64 = sqlx::query_scalar("SELECT is_blocked FROM files WHERE id = 'file-1'")
            .fetch_one(db.pool())
            .await
            .expect("blocked flag");
        assert_eq!(blocked, 0);
        // Audit trail is admin-only and records the appeal decision.
        assert!(
            list_moderation_actions_page(&db, &owner, None, None, None, None, None, 50)
                .await
                .is_err()
        );
        let actions = list_moderation_actions_page(&db, &admin, None, None, None, None, None, 50)
            .await
            .expect("actions");
        assert!(
            actions
                .items
                .iter()
                .any(|action| action.action == "appeal_approved")
        );
    }
}
