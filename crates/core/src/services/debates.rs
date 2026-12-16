//! Debates around content (Khetm Stage 4; master plan §7.4;
//! design contract in `docs/architecture/debates.md`).
//!
//! A debate is an independent social activity associated with one
//! file, folder, or library. It may define structured sides
//! (positions) that participants join; arguments belong to the
//! debate, optionally to a side, with one reply level. Reactions
//! (like/love/insightful, one per user) apply to debates and
//! arguments through the shared reactions table.
//!
//! Initiation/visibility follows the live-session default for
//! unresolved decision #3: anyone who can read/see the associated
//! content — including publicly readable files they do not own,
//! the plan's agreed direction — may start a debate, and debate
//! visibility follows the content. Invisible debates answer
//! `NotFound` everywhere. A debate never grants access to its
//! source file.
//!
//! Posting an argument joins the debate implicitly (with the
//! argument's side, when given); explicit join/leave manage side
//! affiliation. Closed debates accept no new arguments or joins.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, Capability};
use crate::types::{Cursor, Id, Page, PatchField};

use super::feed::{ActivityType, NewActivity};
use super::live::require_associable_capability;
use super::posts::ReactionCount;
use super::{Actor, RequestMeta};

/// Maximum debate title length, in characters.
pub const DEBATE_TITLE_MAX_CHARS: usize = 200;
/// Maximum debate description length, in characters.
pub const DEBATE_DESCRIPTION_MAX_CHARS: usize = 2000;
/// Maximum side label length, in characters.
pub const DEBATE_SIDE_LABEL_MAX_CHARS: usize = 100;
/// Maximum sides per debate (when sides are defined, at least 2).
pub const DEBATE_SIDES_MAX: usize = 6;
/// Maximum argument body length, in characters.
pub const DEBATE_ARGUMENT_MAX_CHARS: usize = 5000;

/// One structured position in a debate.
#[derive(Debug, Clone, Serialize)]
pub struct DebateSideView {
    pub id: String,
    pub label: String,
    pub position: i64,
    pub participant_count: i64,
}

/// One debate, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct DebateView {
    pub id: String,
    pub creator_id: String,
    pub creator_name: String,
    pub creator_avatar_url: Option<String>,
    pub title: String,
    pub description: String,
    /// `file` | `folder` | `library`.
    pub node_kind: String,
    pub node_id: String,
    /// `open` | `closed`.
    pub status: String,
    pub sides: Vec<DebateSideView>,
    pub participant_count: i64,
    pub argument_count: i64,
    pub reactions: Vec<ReactionCount>,
    pub my_reaction: Option<String>,
    pub is_creator: bool,
    pub is_participant: bool,
    pub my_side_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One argument in a debate.
#[derive(Debug, Clone, Serialize)]
pub struct DebateArgumentView {
    pub id: String,
    pub debate_id: String,
    pub side_id: Option<String>,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub parent_argument_id: Option<String>,
    pub body: String,
    pub reactions: Vec<ReactionCount>,
    pub my_reaction: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Create-debate request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateDebateRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// `file` | `folder` | `library`.
    pub node_kind: String,
    pub node_id: String,
    /// Structured positions; empty = open discussion, otherwise
    /// 2..=6 labels.
    #[serde(default)]
    pub sides: Vec<String>,
}

/// Update-debate request body (creator/admin). Tri-state (B-12):
/// absent = unchanged, explicit null clears description (title
/// cannot be cleared), value = set.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateDebateRequest {
    #[serde(default)]
    pub title: PatchField<String>,
    #[serde(default)]
    pub description: PatchField<String>,
}

/// Join-debate request body.
#[derive(Debug, Clone, Deserialize)]
pub struct JoinDebateRequest {
    /// Side to join; absent = neutral participant.
    pub side_id: Option<String>,
}

/// Post-argument request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateArgumentRequest {
    pub body: String,
    pub side_id: Option<String>,
    /// Top-level argument to reply to; absent = top-level.
    pub parent_argument_id: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct DebateRow {
    pub id: String,
    pub creator_id: String,
    pub title: String,
    pub description: String,
    pub node_kind: String,
    pub node_id: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

pub(crate) const DEBATE_COLUMNS: &str = "id, creator_id, title, description, node_kind, \
    node_id, status, created_at, updated_at, deleted_at";

fn debate_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    debate: &DebateRow,
    details: serde_json::Value,
) -> ActivityEvent {
    ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some("debate".to_string()),
        target_id: Some(debate.id.clone()),
        file_id: if debate.node_kind == "file" {
            Some(debate.node_id.clone())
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

fn validate_title(title: &str) -> AppResult<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed.chars().count() > DEBATE_TITLE_MAX_CHARS {
        return Err(AppError::validation_failed("debate.invalid_title"));
    }
    Ok(trimmed.to_string())
}

fn validate_description(description: &str) -> AppResult<String> {
    let trimmed = description.trim();
    if trimmed.chars().count() > DEBATE_DESCRIPTION_MAX_CHARS {
        return Err(AppError::validation_failed("debate.invalid_description"));
    }
    Ok(trimmed.to_string())
}

fn validate_sides(sides: &[String]) -> AppResult<Vec<String>> {
    if sides.is_empty() {
        return Ok(Vec::new());
    }
    if sides.len() < 2 || sides.len() > DEBATE_SIDES_MAX {
        return Err(AppError::validation_failed("debate.invalid_sides"));
    }
    let mut labels = Vec::new();
    for side in sides {
        let label = side.trim();
        if label.is_empty() || label.chars().count() > DEBATE_SIDE_LABEL_MAX_CHARS {
            return Err(AppError::validation_failed("debate.invalid_side_label"));
        }
        labels.push(label.to_string());
    }
    Ok(labels)
}

/// Whether the caller may see this debate: creator/admin, or the
/// associated content is readable/visible to them. Deleted
/// debates are hidden from everyone (mirrors posts).
pub(crate) async fn can_view_debate(db: &Db, actor: &Actor, debate: &DebateRow) -> AppResult<bool> {
    if debate.deleted_at.is_some() {
        return Ok(false);
    }
    if actor.is_admin || debate.creator_id == actor.user_id {
        return Ok(true);
    }
    match debate.node_kind.as_str() {
        "library" => Ok(super::libraries::get_library(db, actor, &debate.node_id)
            .await
            .is_ok()),
        kind => permissions::can(db, Some(actor), kind, &debate.node_id, Capability::Read).await,
    }
}

pub(crate) async fn load_debate(db: &Db, debate_id: &str) -> AppResult<Option<DebateRow>> {
    // Column list is a compile-time constant; AssertSqlSafe
    // records that audit (same pattern as services/activity.rs).
    let sql = format!("SELECT {DEBATE_COLUMNS} FROM debates WHERE id = ?");
    let row: Option<DebateRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(debate_id)
        .fetch_optional(db.pool())
        .await?;
    Ok(row)
}

pub(crate) async fn require_viewable_debate(
    db: &Db,
    actor: &Actor,
    debate_id: &str,
) -> AppResult<DebateRow> {
    let debate = load_debate(db, debate_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if !can_view_debate(db, actor, &debate).await? {
        return Err(AppError::NotFound);
    }
    Ok(debate)
}

async fn reaction_counts(
    db: &Db,
    target_kind: &str,
    target_id: &str,
) -> AppResult<Vec<ReactionCount>> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT kind, COUNT(*) FROM reactions \
         WHERE target_kind = ? AND target_id = ? GROUP BY kind ORDER BY kind ASC",
    )
    .bind(target_kind)
    .bind(target_id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(kind, count)| ReactionCount { kind, count })
        .collect())
}

async fn my_reaction(
    db: &Db,
    actor: &Actor,
    target_kind: &str,
    target_id: &str,
) -> AppResult<Option<String>> {
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT kind FROM reactions \
         WHERE target_kind = ? AND target_id = ? AND user_id = ?",
    )
    .bind(target_kind)
    .bind(target_id)
    .bind(&actor.user_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(kind)
}

async fn to_view(db: &Db, actor: &Actor, debate: DebateRow) -> AppResult<DebateView> {
    let creator_row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(&debate.creator_id)
            .fetch_optional(db.pool())
            .await?;
    let (creator_name, creator_avatar_url) = match creator_row {
        Some((name, hash)) => (name, super::avatar_url(&debate.creator_id, hash.as_deref())),
        None => (String::new(), None),
    };
    let side_rows: Vec<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT s.id, s.label, s.position, \
         (SELECT COUNT(*) FROM debate_participants p WHERE p.side_id = s.id) \
         FROM debate_sides s WHERE s.debate_id = ? \
         ORDER BY s.position ASC, s.id ASC",
    )
    .bind(&debate.id)
    .fetch_all(db.pool())
    .await?;
    let participant_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM debate_participants WHERE debate_id = ?")
            .bind(&debate.id)
            .fetch_one(db.pool())
            .await?;
    let argument_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM debate_arguments \
         WHERE debate_id = ? AND deleted_at IS NULL",
    )
    .bind(&debate.id)
    .fetch_one(db.pool())
    .await?;
    let my_side: Option<Option<String>> = sqlx::query_scalar(
        "SELECT side_id FROM debate_participants \
         WHERE debate_id = ? AND user_id = ?",
    )
    .bind(&debate.id)
    .bind(&actor.user_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(DebateView {
        sides: side_rows
            .into_iter()
            .map(|(id, label, position, participant_count)| DebateSideView {
                id,
                label,
                position,
                participant_count,
            })
            .collect(),
        reactions: reaction_counts(db, "debate", &debate.id).await?,
        my_reaction: my_reaction(db, actor, "debate", &debate.id).await?,
        is_creator: debate.creator_id == actor.user_id && !actor.is_anonymous,
        is_participant: my_side.is_some(),
        my_side_id: my_side.flatten(),
        participant_count,
        argument_count,
        creator_name,
        creator_avatar_url,
        id: debate.id,
        creator_id: debate.creator_id,
        title: debate.title,
        description: debate.description,
        node_kind: debate.node_kind,
        node_id: debate.node_id,
        status: debate.status,
        created_at: debate.created_at,
        updated_at: debate.updated_at,
    })
}

/// Start a debate around content the creator can read/see.
/// Records the `debate_started` social activity.
pub async fn create_debate(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreateDebateRequest,
) -> AppResult<DebateView> {
    let title = validate_title(&req.title)?;
    let description = validate_description(&req.description)?;
    require_associable_capability(
        db,
        actor,
        &req.node_kind,
        &req.node_id,
        Capability::Debate,
        "debate.invalid_node_kind",
    )
    .await?;
    let sides = validate_sides(&req.sides)?;
    let now = now_epoch_ms();
    let debate = DebateRow {
        id: Id::new().to_string(),
        creator_id: actor.user_id.clone(),
        title,
        description,
        node_kind: req.node_kind.clone(),
        node_id: req.node_id.clone(),
        status: "open".to_string(),
        created_at: now,
        updated_at: now,
        deleted_at: None,
    };
    let event = debate_event(
        actor,
        meta,
        "debate.created",
        &debate,
        json!({ "node_kind": debate.node_kind, "node_id": debate.node_id,
                "sides": sides.len() }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO debates (id, creator_id, title, description, node_kind, node_id, \
         status, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, 'open', ?, ?)",
    )
    .bind(&debate.id)
    .bind(&debate.creator_id)
    .bind(&debate.title)
    .bind(&debate.description)
    .bind(&debate.node_kind)
    .bind(&debate.node_id)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    for (position, label) in sides.iter().enumerate() {
        sqlx::query(
            "INSERT INTO debate_sides (id, debate_id, label, position, created_at) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(Id::new().to_string())
        .bind(&debate.id)
        .bind(label)
        .bind(i64::try_from(position).unwrap_or(i64::MAX))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO debate_participants (debate_id, user_id, side_id, joined_at) \
         VALUES (?, ?, NULL, ?)",
    )
    .bind(&debate.id)
    .bind(&debate.creator_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    // One social activity; walls distribute this single row.
    let mut activity =
        NewActivity::new(&actor.user_id, ActivityType::DebateStarted).target("debate", &debate.id);
    activity = match debate.node_kind.as_str() {
        "library" => activity.library(&debate.node_id),
        kind => activity.node(kind, &debate.node_id),
    };
    super::feed::record(&mut tx, &activity).await?;
    // Notify creator followers and file/library followers (B-09).
    super::notifications::notify_followers(
        &mut tx,
        "user",
        &debate.creator_id,
        &debate.creator_id,
        super::notifications::NotificationKind::DebateStarted,
        "debate",
        &debate.id,
    )
    .await?;
    if debate.node_kind == "file" || debate.node_kind == "library" {
        super::notifications::notify_followers(
            &mut tx,
            &debate.node_kind,
            &debate.node_id,
            &debate.creator_id,
            super::notifications::NotificationKind::DebateStarted,
            "debate",
            &debate.id,
        )
        .await?;
    }
    tx.commit().await?;
    to_view(db, actor, debate).await
}

/// Fetch one viewable debate.
pub async fn get_debate(db: &Db, actor: &Actor, debate_id: &str) -> AppResult<DebateView> {
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    to_view(db, actor, debate).await
}

/// List debates the caller may see, most recently active first
/// (latest argument, else creation). `status` and
/// `node_kind`/`node_id` filter; visibility is evaluated per
/// candidate after a bounded overfetch.
pub async fn list_debates(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    limit: i64,
) -> AppResult<Vec<DebateView>> {
    Ok(
        list_debates_page(db, actor, status, node_kind, node_id, None, limit)
            .await?
            .items,
    )
}

/// Cursor-paginated debates (B-08), newest first by
/// `(created_at, id)` with visibility-filtered batch scanning.
/// (Ordering changed from latest-argument activity to creation so
/// the cursor is stable: an argument posted mid-walk no longer
/// reshuffles pages.)
pub async fn list_debates_page(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<DebateView>> {
    if let Some(status) = status
        && !matches!(status, "open" | "closed")
    {
        return Err(AppError::validation_failed("debate.invalid_status"));
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let mut scan: Option<Cursor> = cursor.map(Cursor::decode).transpose()?;
    let mut items: Vec<DebateView> = Vec::new();
    let mut exhausted = false;
    for _ in 0..20 {
        if items.len() >= page_size {
            break;
        }
        let mut query = sqlx::QueryBuilder::new(format!(
            "SELECT {DEBATE_COLUMNS} FROM debates WHERE deleted_at IS NULL"
        ));
        if let Some(status) = status {
            query.push(" AND status = ");
            query.push_bind(status.to_string());
        }
        if let (Some(kind), Some(id)) = (node_kind, node_id) {
            query.push(" AND node_kind = ");
            query.push_bind(kind.to_string());
            query.push(" AND node_id = ");
            query.push_bind(id.to_string());
        }
        if let Some(cursor) = &scan {
            query.push(" AND (created_at < ");
            query.push_bind(cursor.created_at_ms);
            query.push(" OR (created_at = ");
            query.push_bind(cursor.created_at_ms);
            query.push(" AND id < ");
            query.push_bind(cursor.id.clone());
            query.push("))");
        }
        query.push(" ORDER BY created_at DESC, id DESC LIMIT ");
        query.push_bind(super::posts::POST_SCAN_BATCH + 1);
        let rows: Vec<DebateRow> = query.build_query_as().fetch_all(db.pool()).await?;
        if rows.is_empty() {
            exhausted = true;
            break;
        }
        let batch_len = rows.len();
        for row in rows {
            scan = Some(Cursor {
                created_at_ms: row.created_at,
                id: row.id.clone(),
            });
            if items.len() >= page_size {
                break;
            }
            if can_view_debate(db, actor, &row).await? {
                items.push(to_view(db, actor, row).await?);
            }
        }
        if batch_len <= super::posts::POST_SCAN_BATCH as usize {
            if items.len() < page_size {
                exhausted = true;
            }
            break;
        }
    }
    let next_page_token = if exhausted {
        None
    } else if items.len() >= page_size {
        items.last().map(|last| {
            Cursor {
                created_at_ms: last.created_at,
                id: last.id.clone(),
            }
            .encode()
        })
    } else {
        scan.map(|cursor| cursor.encode())
    };
    Ok(Page {
        items,
        next_page_token,
    })
}

/// Update title/description (creator/admin only).
pub async fn update_debate(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
    req: &UpdateDebateRequest,
) -> AppResult<DebateView> {
    let mut debate = require_viewable_debate(db, actor, debate_id).await?;
    if !actor.is_admin && debate.creator_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    match &req.title {
        PatchField::Absent => {}
        PatchField::Clear => return Err(AppError::validation_failed("debate.invalid_title")),
        PatchField::Set(title) => debate.title = validate_title(title)?,
    }
    match &req.description {
        PatchField::Absent => {}
        PatchField::Clear => debate.description = String::new(),
        PatchField::Set(description) => {
            debate.description = validate_description(description)?;
        }
    }
    let now = now_epoch_ms();
    let event = debate_event(actor, meta, "debate.updated", &debate, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE debates SET title = ?, description = ?, updated_at = ? \
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(&debate.title)
    .bind(&debate.description)
    .bind(now)
    .bind(&debate.id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    debate.updated_at = now;
    to_view(db, actor, debate).await
}

/// Close or reopen a debate (creator/admin only). Closed debates
/// accept no new arguments or joins.
pub async fn set_debate_status(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
    status: &str,
) -> AppResult<DebateView> {
    let mut debate = require_viewable_debate(db, actor, debate_id).await?;
    if !actor.is_admin && debate.creator_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let audit_action = match status {
        "closed" => "debate.closed",
        "open" => "debate.reopened",
        _ => return Err(AppError::validation_failed("debate.invalid_status")),
    };
    if debate.status == status {
        return to_view(db, actor, debate).await;
    }
    let now = now_epoch_ms();
    let event = debate_event(actor, meta, audit_action, &debate, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE debates SET status = ?, updated_at = ? WHERE id = ?")
        .bind(status)
        .bind(now)
        .bind(&debate.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    debate.status = status.to_string();
    debate.updated_at = now;
    to_view(db, actor, debate).await
}

/// Soft-delete a debate (creator/admin only).
pub async fn delete_debate(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
) -> AppResult<()> {
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    if !actor.is_admin && debate.creator_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let now = now_epoch_ms();
    let event = debate_event(actor, meta, "debate.deleted", &debate, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE debates SET deleted_at = ?, updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(now)
        .bind(&debate.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

async fn require_side(db: &Db, debate_id: &str, side_id: &str) -> AppResult<()> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM debate_sides WHERE id = ? AND debate_id = ?)",
    )
    .bind(side_id)
    .bind(debate_id)
    .fetch_one(db.pool())
    .await?;
    if !exists {
        return Err(AppError::validation_failed("debate.invalid_side"));
    }
    Ok(())
}

/// Join a debate, optionally on a side. Rejoining with a different
/// side switches affiliation. Closed debates cannot be joined.
pub async fn join_debate(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
    req: &JoinDebateRequest,
) -> AppResult<DebateView> {
    actor.require_authenticated()?;
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    super::require_associated_capability(
        db,
        actor,
        &debate.node_kind,
        &debate.node_id,
        Capability::Debate,
    )
    .await?;
    if debate.status != "open" {
        return Err(AppError::validation_failed("debate.closed"));
    }
    if let Some(side_id) = &req.side_id {
        require_side(db, &debate.id, side_id).await?;
    }
    let now = now_epoch_ms();
    let event = debate_event(
        actor,
        meta,
        "debate.joined",
        &debate,
        json!({ "side_id": req.side_id }),
    );
    let mut tx = db.pool().begin().await?;
    let changed = sqlx::query(
        "INSERT INTO debate_participants (debate_id, user_id, side_id, joined_at) \
         VALUES (?, ?, ?, ?) \
         ON CONFLICT(debate_id, user_id) DO UPDATE SET side_id = excluded.side_id \
         WHERE debate_participants.side_id IS NOT excluded.side_id",
    )
    .bind(&debate.id)
    .bind(&actor.user_id)
    .bind(&req.side_id)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    to_view(db, actor, debate).await
}

/// Leave a debate. The creator closes/deletes instead of leaving.
pub async fn leave_debate(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
) -> AppResult<DebateView> {
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    if debate.creator_id == actor.user_id {
        return Err(AppError::validation_failed("debate.creator_cannot_leave"));
    }
    let event = debate_event(actor, meta, "debate.left", &debate, json!({}));
    let mut tx = db.pool().begin().await?;
    let changed =
        sqlx::query("DELETE FROM debate_participants WHERE debate_id = ? AND user_id = ?")
            .bind(&debate.id)
            .bind(&actor.user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    if changed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    to_view(db, actor, debate).await
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ArgumentRow {
    id: String,
    debate_id: String,
    side_id: Option<String>,
    author_id: String,
    parent_argument_id: Option<String>,
    body: String,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

async fn load_argument(db: &Db, argument_id: &str) -> AppResult<Option<ArgumentRow>> {
    let row: Option<ArgumentRow> = sqlx::query_as(
        "SELECT id, debate_id, side_id, author_id, parent_argument_id, body, \
         deleted_at, created_at, updated_at \
         FROM debate_arguments WHERE id = ?",
    )
    .bind(argument_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row)
}

/// Resolve a reaction target argument to its debate, enforcing
/// debate visibility (used by the shared reactions endpoints).
pub(crate) async fn require_argument_debate(
    db: &Db,
    actor: &Actor,
    argument_id: &str,
) -> AppResult<DebateRow> {
    let argument = load_argument(db, argument_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if argument.deleted_at.is_some() {
        return Err(AppError::NotFound);
    }
    require_viewable_debate(db, actor, &argument.debate_id).await
}

async fn to_argument_view(
    db: &Db,
    actor: &Actor,
    argument: ArgumentRow,
) -> AppResult<DebateArgumentView> {
    let author_row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(&argument.author_id)
            .fetch_optional(db.pool())
            .await?;
    let (author_name, author_avatar_url) = match author_row {
        Some((name, hash)) => (
            name,
            super::avatar_url(&argument.author_id, hash.as_deref()),
        ),
        None => (String::new(), None),
    };
    Ok(DebateArgumentView {
        reactions: reaction_counts(db, "debate_argument", &argument.id).await?,
        my_reaction: my_reaction(db, actor, "debate_argument", &argument.id).await?,
        author_name,
        author_avatar_url,
        id: argument.id,
        debate_id: argument.debate_id,
        side_id: argument.side_id,
        author_id: argument.author_id,
        parent_argument_id: argument.parent_argument_id,
        body: argument.body,
        created_at: argument.created_at,
        updated_at: argument.updated_at,
    })
}

/// Post an argument (one reply level). Anyone who can view an open
/// debate may argue; posting joins the debate implicitly.
pub async fn create_argument(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
    req: &CreateArgumentRequest,
) -> AppResult<DebateArgumentView> {
    actor.require_authenticated()?;
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    super::require_associated_capability(
        db,
        actor,
        &debate.node_kind,
        &debate.node_id,
        Capability::Debate,
    )
    .await?;
    if debate.status != "open" {
        return Err(AppError::validation_failed("debate.closed"));
    }
    let body = req.body.trim();
    if body.is_empty() || body.chars().count() > DEBATE_ARGUMENT_MAX_CHARS {
        return Err(AppError::validation_failed("debate.invalid_argument"));
    }
    if let Some(side_id) = &req.side_id {
        require_side(db, &debate.id, side_id).await?;
    }
    if let Some(parent_id) = &req.parent_argument_id {
        let parent = load_argument(db, parent_id)
            .await?
            .ok_or(AppError::NotFound)?;
        if parent.debate_id != debate.id || parent.deleted_at.is_some() {
            return Err(AppError::NotFound);
        }
        if parent.parent_argument_id.is_some() {
            return Err(AppError::validation_failed("debate.reply_too_deep"));
        }
    }
    let now = now_epoch_ms();
    let argument = ArgumentRow {
        id: Id::new().to_string(),
        debate_id: debate.id.clone(),
        side_id: req.side_id.clone(),
        author_id: actor.user_id.clone(),
        parent_argument_id: req.parent_argument_id.clone(),
        body: body.to_string(),
        deleted_at: None,
        created_at: now,
        updated_at: now,
    };
    let event = debate_event(
        actor,
        meta,
        "debate.argument_posted",
        &debate,
        json!({ "argument_id": argument.id, "side_id": argument.side_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO debate_arguments (id, debate_id, side_id, author_id, \
         parent_argument_id, body, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&argument.id)
    .bind(&argument.debate_id)
    .bind(&argument.side_id)
    .bind(&argument.author_id)
    .bind(&argument.parent_argument_id)
    .bind(&argument.body)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    // Implicit participation (keeps an existing side affiliation
    // when the argument names none).
    sqlx::query(
        "INSERT INTO debate_participants (debate_id, user_id, side_id, joined_at) \
         VALUES (?, ?, ?, ?) \
         ON CONFLICT(debate_id, user_id) DO UPDATE \
         SET side_id = COALESCE(excluded.side_id, debate_participants.side_id)",
    )
    .bind(&debate.id)
    .bind(&actor.user_id)
    .bind(&req.side_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    // Notify debate creator and parent-argument author (B-09),
    // once each.
    let mut recipients = vec![debate.creator_id.clone()];
    if let Some(parent_id) = &req.parent_argument_id {
        let parent_author: Option<String> =
            sqlx::query_scalar("SELECT author_id FROM debate_arguments WHERE id = ?")
                .bind(parent_id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(parent_author) = parent_author
            && !recipients.contains(&parent_author)
        {
            recipients.push(parent_author);
        }
    }
    for recipient in recipients {
        super::notifications::notify_social(
            &mut tx,
            &recipient,
            &actor.user_id,
            super::notifications::NotificationKind::DebateArgument,
            "debate",
            &debate.id,
        )
        .await?;
    }
    tx.commit().await?;
    to_argument_view(db, actor, argument).await
}

/// List arguments, oldest first. Anyone who can view the debate
/// may read its arguments.
pub async fn list_arguments(
    db: &Db,
    actor: &Actor,
    debate_id: &str,
    limit: i64,
) -> AppResult<Vec<DebateArgumentView>> {
    Ok(list_arguments_page(db, actor, debate_id, None, limit)
        .await?
        .items)
}

/// Cursor-paginated arguments (B-08), oldest first.
pub async fn list_arguments_page(
    db: &Db,
    actor: &Actor,
    debate_id: &str,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<DebateArgumentView>> {
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(
        "SELECT id, debate_id, side_id, author_id, parent_argument_id, body, \
         deleted_at, created_at, updated_at \
         FROM debate_arguments WHERE debate_id = ",
    );
    query.push_bind(debate.id.clone());
    query.push(" AND deleted_at IS NULL");
    if let Some(cursor) = &cursor {
        query.push(" AND (created_at > ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND id > ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY created_at ASC, id ASC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    let rows: Vec<ArgumentRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    let mut items = Vec::new();
    for row in page.items {
        items.push(to_argument_view(db, actor, row).await?);
    }
    Ok(Page {
        items,
        next_page_token: page.next_page_token,
    })
}

/// Delete an argument (author or admin).
pub async fn delete_argument(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    debate_id: &str,
    argument_id: &str,
) -> AppResult<()> {
    let debate = require_viewable_debate(db, actor, debate_id).await?;
    let argument = load_argument(db, argument_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if argument.debate_id != debate.id || argument.deleted_at.is_some() {
        return Err(AppError::NotFound);
    }
    if !actor.is_admin && argument.author_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let event = debate_event(
        actor,
        meta,
        "debate.argument_deleted",
        &debate,
        json!({ "argument_id": argument_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE debate_arguments SET deleted_at = ? WHERE id = ?")
        .bind(now_epoch_ms())
        .bind(argument_id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::posts::{SetReactionRequest, set_reaction};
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

    fn create_req(node_id: &str) -> CreateDebateRequest {
        CreateDebateRequest {
            title: "Was the ending earned?".to_string(),
            description: String::new(),
            node_kind: "file".to_string(),
            node_id: node_id.to_string(),
            sides: vec!["Earned".to_string(), "Forced".to_string()],
        }
    }

    #[tokio::test]
    async fn debate_flow_sides_arguments_reactions() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "reader-1").await;
        seed_user(&db, "reader-2").await;
        seed_file(&db, "owner-1", "file-1", "public").await;
        let owner = Actor::new("owner-1", false);
        let reader = Actor::new("reader-1", false);
        let reader2 = Actor::new("reader-2", false);
        let meta = RequestMeta::default();

        // A non-owner may debate a publicly readable file (§7.4).
        let debate = create_debate(&db, &reader, &meta, &create_req("file-1"))
            .await
            .expect("create debate");
        assert_eq!(debate.sides.len(), 2);
        assert_eq!(debate.participant_count, 1);
        let earned = debate.sides[0].id.clone();
        let forced = debate.sides[1].id.clone();

        let joined = join_debate(
            &db,
            &reader2,
            &meta,
            &debate.id,
            &JoinDebateRequest {
                side_id: Some(forced.clone()),
            },
        )
        .await
        .expect("join side");
        assert_eq!(joined.my_side_id.as_deref(), Some(forced.as_str()));
        assert_eq!(joined.sides[1].participant_count, 1);

        let argument = create_argument(
            &db,
            &reader,
            &meta,
            &debate.id,
            &CreateArgumentRequest {
                body: "Chapter 9 sets it up.".to_string(),
                side_id: Some(earned.clone()),
                parent_argument_id: None,
            },
        )
        .await
        .expect("argument");
        let reply = create_argument(
            &db,
            &reader2,
            &meta,
            &debate.id,
            &CreateArgumentRequest {
                body: "Chapter 9 contradicts it.".to_string(),
                side_id: Some(forced.clone()),
                parent_argument_id: Some(argument.id.clone()),
            },
        )
        .await
        .expect("reply");
        // One reply level only.
        assert!(
            create_argument(
                &db,
                &reader,
                &meta,
                &debate.id,
                &CreateArgumentRequest {
                    body: "too deep".to_string(),
                    side_id: None,
                    parent_argument_id: Some(reply.id.clone()),
                },
            )
            .await
            .is_err()
        );

        // Reactions on debate + argument via shared endpoints.
        set_reaction(
            &db,
            &owner,
            &meta,
            "debate",
            &debate.id,
            &SetReactionRequest {
                kind: "insightful".to_string(),
            },
        )
        .await
        .expect("react debate");
        set_reaction(
            &db,
            &owner,
            &meta,
            "debate_argument",
            &argument.id,
            &SetReactionRequest {
                kind: "like".to_string(),
            },
        )
        .await
        .expect("react argument");
        let view = get_debate(&db, &owner, &debate.id).await.expect("view");
        assert_eq!(view.argument_count, 2);
        assert_eq!(view.participant_count, 2);
        assert_eq!(view.reactions.len(), 1);

        // Closing stops arguments and joins.
        set_debate_status(&db, &reader, &meta, &debate.id, "closed")
            .await
            .expect("close");
        assert!(
            create_argument(
                &db,
                &reader,
                &meta,
                &debate.id,
                &CreateArgumentRequest {
                    body: "late".to_string(),
                    side_id: None,
                    parent_argument_id: None,
                },
            )
            .await
            .is_err()
        );

        let activities: Vec<String> = sqlx::query_scalar(
            "SELECT activity_type FROM social_activities WHERE target_kind = 'debate'",
        )
        .fetch_all(db.pool())
        .await
        .expect("activities");
        assert_eq!(activities, vec!["debate_started".to_string()]);
    }

    #[tokio::test]
    async fn visibility_follows_content() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-selected", "selected").await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let debate = create_debate(&db, &owner, &meta, &create_req("file-selected"))
            .await
            .expect("create");
        assert!(get_debate(&db, &outsider, &debate.id).await.is_err());
        assert!(
            create_argument(
                &db,
                &outsider,
                &meta,
                &debate.id,
                &CreateArgumentRequest {
                    body: "sneak".to_string(),
                    side_id: None,
                    parent_argument_id: None,
                },
            )
            .await
            .is_err()
        );
        assert!(
            create_debate(&db, &outsider, &meta, &create_req("file-selected"))
                .await
                .is_err(),
            "cannot debate content you cannot read"
        );
        let listed = list_debates(&db, &outsider, Some("open"), None, None, 50)
            .await
            .expect("list");
        assert!(listed.is_empty());

        // Side validation: exactly 0 or 2..=6 sides.
        let mut req = create_req("file-selected");
        req.sides = vec!["Only".to_string()];
        assert!(create_debate(&db, &owner, &meta, &req).await.is_err());
        req.sides = Vec::new();
        let open = create_debate(&db, &owner, &meta, &req)
            .await
            .expect("sideless debate");
        assert!(open.sides.is_empty());
    }
}
