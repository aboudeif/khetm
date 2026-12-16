//! Live sessions around content (Khetm Stage 4; master plan §7.3;
//! design contract in `docs/architecture/live.md`).
//!
//! A session is associated with one file, folder, or library and
//! moves scheduled → live → ended (or scheduled → cancelled). The
//! host presents content — optionally a page range
//! (`presented_from`/`presented_to`) — and participants join,
//! watch the viewer count, and discuss in session messages.
//!
//! Two plan rules are load-bearing:
//! - Presentation never grants file access (§7.3): starting,
//!   joining, or viewing a session changes nothing in the
//!   permission engine; the full file stays governed by its
//!   sharing permissions, download included.
//! - Visibility follows the associated content. Initiation on
//!   Selected files is unresolved decision #3; documented
//!   default: anyone who can read/see the content may host a
//!   session around it, and only people who can read/see the
//!   content can see the session. Invisible sessions answer
//!   `NotFound` everywhere (no existence oracle).
//!
//! Transport is unresolved decision #9: no media stack is built
//! here. `transport_kind`/`join_url` are the provider-agnostic
//! seam ('none', or 'external' with an https join URL) so a
//! WebRTC/HLS transport can plug in later. Nothing is recorded.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, Capability};
use crate::types::{Cursor, Id, Page, PatchField};

use super::feed::{ActivityType, NewActivity};
use super::{Actor, RequestMeta};

/// Maximum session title length, in characters.
pub const LIVE_TITLE_MAX_CHARS: usize = 200;
/// Maximum session description length, in characters.
pub const LIVE_DESCRIPTION_MAX_CHARS: usize = 2000;
/// Maximum session message length, in characters.
pub const LIVE_MESSAGE_MAX_CHARS: usize = 2000;
/// Maximum join URL length, in characters.
pub const LIVE_JOIN_URL_MAX_CHARS: usize = 2048;

/// One live session, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct LiveSessionView {
    pub id: String,
    pub host_id: String,
    pub host_name: String,
    pub host_avatar_url: Option<String>,
    pub title: String,
    pub description: String,
    /// `file` | `folder` | `library`.
    pub node_kind: String,
    pub node_id: String,
    /// `scheduled` | `live` | `ended` | `cancelled`.
    pub status: String,
    pub scheduled_at: Option<i64>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// `none` | `external` (transport seam, decision #9).
    pub transport_kind: String,
    pub join_url: Option<String>,
    /// Presented page/portion range (presentation metadata only;
    /// never an access grant).
    pub presented_from: Option<i64>,
    pub presented_to: Option<i64>,
    /// Participants currently present (host included).
    pub viewer_count: i64,
    pub is_host: bool,
    pub is_participant: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One session discussion message.
#[derive(Debug, Clone, Serialize)]
pub struct LiveMessageView {
    pub id: String,
    pub session_id: String,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub body: String,
    pub created_at: i64,
}

/// Create-session request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateLiveSessionRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// `file` | `folder` | `library`.
    pub node_kind: String,
    pub node_id: String,
    pub scheduled_at: Option<i64>,
    /// `none` (default) | `external`.
    pub transport_kind: Option<String>,
    pub join_url: Option<String>,
    pub presented_from: Option<i64>,
    pub presented_to: Option<i64>,
}

/// Update-session request body (host/admin, scheduled sessions).
/// Tri-state (B-12): absent = unchanged, explicit null = clear
/// (description, scheduled_at, join_url, presented range), value
/// = set. Title/transport cannot be cleared.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateLiveSessionRequest {
    #[serde(default)]
    pub title: PatchField<String>,
    #[serde(default)]
    pub description: PatchField<String>,
    #[serde(default)]
    pub scheduled_at: PatchField<i64>,
    #[serde(default)]
    pub transport_kind: PatchField<String>,
    #[serde(default)]
    pub join_url: PatchField<String>,
    #[serde(default)]
    pub presented_from: PatchField<i64>,
    #[serde(default)]
    pub presented_to: PatchField<i64>,
}

/// Post-message request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateLiveMessageRequest {
    pub body: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct LiveSessionRow {
    pub id: String,
    pub host_id: String,
    pub title: String,
    pub description: String,
    pub node_kind: String,
    pub node_id: String,
    pub status: String,
    pub scheduled_at: Option<i64>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub transport_kind: String,
    pub join_url: Option<String>,
    pub presented_from: Option<i64>,
    pub presented_to: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

pub(crate) const LIVE_SESSION_COLUMNS: &str = "id, host_id, title, description, node_kind, \
    node_id, status, scheduled_at, started_at, ended_at, transport_kind, join_url, \
    presented_from, presented_to, created_at, updated_at, deleted_at";

fn live_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    session: &LiveSessionRow,
    details: serde_json::Value,
) -> ActivityEvent {
    ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some("live_session".to_string()),
        target_id: Some(session.id.clone()),
        file_id: if session.node_kind == "file" {
            Some(session.node_id.clone())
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
    if trimmed.is_empty() || trimmed.chars().count() > LIVE_TITLE_MAX_CHARS {
        return Err(AppError::validation_failed("live.invalid_title"));
    }
    Ok(trimmed.to_string())
}

fn validate_description(description: &str) -> AppResult<String> {
    let trimmed = description.trim();
    if trimmed.chars().count() > LIVE_DESCRIPTION_MAX_CHARS {
        return Err(AppError::validation_failed("live.invalid_description"));
    }
    Ok(trimmed.to_string())
}

/// Validate the transport seam: 'none' carries no URL; 'external'
/// requires an https join URL (provider-agnostic, decision #9).
fn validate_transport(
    transport_kind: Option<&str>,
    join_url: Option<&str>,
) -> AppResult<(String, Option<String>)> {
    match transport_kind.unwrap_or("none") {
        "none" => Ok(("none".to_string(), None)),
        "external" => {
            let url = join_url.map(str::trim).filter(|url| !url.is_empty());
            let Some(url) = url else {
                return Err(AppError::validation_failed("live.join_url_required"));
            };
            if !url.starts_with("https://") || url.chars().count() > LIVE_JOIN_URL_MAX_CHARS {
                return Err(AppError::validation_failed("live.invalid_join_url"));
            }
            Ok(("external".to_string(), Some(url.to_string())))
        }
        _ => Err(AppError::validation_failed("live.invalid_transport")),
    }
}

fn validate_presented_range(from: Option<i64>, to: Option<i64>) -> AppResult<()> {
    if from.is_some_and(|value| value < 0) || to.is_some_and(|value| value < 0) {
        return Err(AppError::validation_failed("live.invalid_presented_range"));
    }
    if let (Some(from), Some(to)) = (from, to)
        && from > to
    {
        return Err(AppError::validation_failed("live.invalid_presented_range"));
    }
    Ok(())
}

/// The caller may associate content they can read/see (decision #3
/// default). Invisible content answers `NotFound`.
pub(crate) async fn require_associable_content(
    db: &Db,
    actor: &Actor,
    node_kind: &str,
    node_id: &str,
    invalid_kind_key: &'static str,
) -> AppResult<()> {
    require_associable_capability(
        db,
        actor,
        node_kind,
        node_id,
        Capability::Read,
        invalid_kind_key,
    )
    .await
}

/// Like [`require_associable_content`] for a specific capability
/// (B-03): Broadcast to host a live session, Debate to start/join/
/// argue, Comment to message. Reader defaults apply; explicit
/// Deny rules block.
pub(crate) async fn require_associable_capability(
    db: &Db,
    actor: &Actor,
    node_kind: &str,
    node_id: &str,
    capability: Capability,
    invalid_kind_key: &'static str,
) -> AppResult<()> {
    match node_kind {
        "file" | "folder" | "library" => {
            super::require_associated_capability(db, actor, node_kind, node_id, capability).await
        }
        _ => Err(AppError::validation_failed(invalid_kind_key)),
    }
}

/// Whether the caller may see this session: host/admin, or the
/// associated content is readable/visible to them. Deleted
/// sessions are hidden from everyone (mirrors posts).
pub(crate) async fn can_view_session(
    db: &Db,
    actor: &Actor,
    session: &LiveSessionRow,
) -> AppResult<bool> {
    if session.deleted_at.is_some() {
        return Ok(false);
    }
    if actor.is_admin || session.host_id == actor.user_id {
        return Ok(true);
    }
    match session.node_kind.as_str() {
        "library" => Ok(super::libraries::get_library(db, actor, &session.node_id)
            .await
            .is_ok()),
        kind => permissions::can(db, Some(actor), kind, &session.node_id, Capability::Read).await,
    }
}

pub(crate) async fn load_session(db: &Db, session_id: &str) -> AppResult<Option<LiveSessionRow>> {
    // Column list is a compile-time constant; AssertSqlSafe
    // records that audit (same pattern as services/activity.rs).
    let sql = format!("SELECT {LIVE_SESSION_COLUMNS} FROM live_sessions WHERE id = ?");
    let row: Option<LiveSessionRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(session_id)
        .fetch_optional(db.pool())
        .await?;
    Ok(row)
}

async fn require_viewable_session(
    db: &Db,
    actor: &Actor,
    session_id: &str,
) -> AppResult<LiveSessionRow> {
    let session = load_session(db, session_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if !can_view_session(db, actor, &session).await? {
        return Err(AppError::NotFound);
    }
    Ok(session)
}

async fn to_view(db: &Db, actor: &Actor, session: LiveSessionRow) -> AppResult<LiveSessionView> {
    let host_row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(&session.host_id)
            .fetch_optional(db.pool())
            .await?;
    let (host_name, host_avatar_url) = match host_row {
        Some((name, hash)) => (name, super::avatar_url(&session.host_id, hash.as_deref())),
        None => (String::new(), None),
    };
    let viewer_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM live_participants \
         WHERE session_id = ? AND left_at IS NULL",
    )
    .bind(&session.id)
    .fetch_one(db.pool())
    .await?;
    let is_participant: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM live_participants \
         WHERE session_id = ? AND user_id = ? AND left_at IS NULL)",
    )
    .bind(&session.id)
    .bind(&actor.user_id)
    .fetch_one(db.pool())
    .await?;
    Ok(LiveSessionView {
        is_host: session.host_id == actor.user_id && !actor.is_anonymous,
        is_participant,
        viewer_count,
        host_name,
        host_avatar_url,
        id: session.id,
        host_id: session.host_id,
        title: session.title,
        description: session.description,
        node_kind: session.node_kind,
        node_id: session.node_id,
        status: session.status,
        scheduled_at: session.scheduled_at,
        started_at: session.started_at,
        ended_at: session.ended_at,
        transport_kind: session.transport_kind,
        join_url: session.join_url,
        presented_from: session.presented_from,
        presented_to: session.presented_to,
        created_at: session.created_at,
        updated_at: session.updated_at,
    })
}

/// Create a scheduled session around content the host can read/see.
pub async fn create_session(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreateLiveSessionRequest,
) -> AppResult<LiveSessionView> {
    let title = validate_title(&req.title)?;
    let description = validate_description(&req.description)?;
    require_associable_capability(
        db,
        actor,
        &req.node_kind,
        &req.node_id,
        Capability::Broadcast,
        "live.invalid_node_kind",
    )
    .await?;
    let (transport_kind, join_url) =
        validate_transport(req.transport_kind.as_deref(), req.join_url.as_deref())?;
    validate_presented_range(req.presented_from, req.presented_to)?;
    let now = now_epoch_ms();
    let session = LiveSessionRow {
        id: Id::new().to_string(),
        host_id: actor.user_id.clone(),
        title,
        description,
        node_kind: req.node_kind.clone(),
        node_id: req.node_id.clone(),
        status: "scheduled".to_string(),
        scheduled_at: req.scheduled_at,
        started_at: None,
        ended_at: None,
        transport_kind,
        join_url,
        presented_from: req.presented_from,
        presented_to: req.presented_to,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    };
    let event = live_event(
        actor,
        meta,
        "live.created",
        &session,
        json!({ "node_kind": session.node_kind, "node_id": session.node_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO live_sessions (id, host_id, title, description, node_kind, node_id, \
         status, scheduled_at, transport_kind, join_url, presented_from, presented_to, \
         created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, 'scheduled', ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&session.id)
    .bind(&session.host_id)
    .bind(&session.title)
    .bind(&session.description)
    .bind(&session.node_kind)
    .bind(&session.node_id)
    .bind(session.scheduled_at)
    .bind(&session.transport_kind)
    .bind(&session.join_url)
    .bind(session.presented_from)
    .bind(session.presented_to)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO live_participants (session_id, user_id, role, joined_at) \
         VALUES (?, ?, 'host', ?)",
    )
    .bind(&session.id)
    .bind(&session.host_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    to_view(db, actor, session).await
}

/// Fetch one viewable session.
pub async fn get_session(db: &Db, actor: &Actor, session_id: &str) -> AppResult<LiveSessionView> {
    let session = require_viewable_session(db, actor, session_id).await?;
    to_view(db, actor, session).await
}

/// List sessions the caller may see, newest first. `status`
/// filters the lifecycle state; `node_kind`/`node_id` scope to one
/// piece of content (the file/library activity area). Visibility
/// is evaluated per candidate after a bounded overfetch, like
/// Stage 2 post listing.
pub async fn list_sessions(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    limit: i64,
) -> AppResult<Vec<LiveSessionView>> {
    Ok(
        list_sessions_page(db, actor, status, node_kind, node_id, None, limit)
            .await?
            .items,
    )
}

/// Cursor-paginated sessions (B-08), newest first by
/// `(created_at, id)` with visibility-filtered batch scanning.
pub async fn list_sessions_page(
    db: &Db,
    actor: &Actor,
    status: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<LiveSessionView>> {
    if let Some(status) = status
        && !matches!(status, "scheduled" | "live" | "ended" | "cancelled")
    {
        return Err(AppError::validation_failed("live.invalid_status"));
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let mut scan: Option<Cursor> = cursor.map(Cursor::decode).transpose()?;
    let mut items: Vec<LiveSessionView> = Vec::new();
    let mut exhausted = false;
    for _ in 0..20 {
        if items.len() >= page_size {
            break;
        }
        let mut query = sqlx::QueryBuilder::new(format!(
            "SELECT {LIVE_SESSION_COLUMNS} FROM live_sessions WHERE deleted_at IS NULL"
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
        let rows: Vec<LiveSessionRow> = query.build_query_as().fetch_all(db.pool()).await?;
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
            if can_view_session(db, actor, &row).await? {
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

/// Update a scheduled session (host/admin only).
pub async fn update_session(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
    req: &UpdateLiveSessionRequest,
) -> AppResult<LiveSessionView> {
    let mut session = require_viewable_session(db, actor, session_id).await?;
    if !actor.is_admin && session.host_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    if session.status != "scheduled" {
        return Err(AppError::validation_failed("live.not_scheduled"));
    }
    match &req.title {
        PatchField::Absent => {}
        PatchField::Clear => return Err(AppError::validation_failed("live.invalid_title")),
        PatchField::Set(title) => session.title = validate_title(title)?,
    }
    match &req.description {
        PatchField::Absent => {}
        PatchField::Clear => session.description = String::new(),
        PatchField::Set(description) => {
            session.description = validate_description(description)?;
        }
    }
    req.scheduled_at.apply(&mut session.scheduled_at);
    if !req.transport_kind.is_absent() || !req.join_url.is_absent() {
        let transport = match &req.transport_kind {
            PatchField::Absent => Some(session.transport_kind.as_str()),
            PatchField::Clear => {
                return Err(AppError::validation_failed("live.invalid_transport"));
            }
            PatchField::Set(kind) => Some(kind.as_str()),
        };
        let join = match &req.join_url {
            PatchField::Absent => session.join_url.as_deref(),
            PatchField::Clear => None,
            PatchField::Set(url) => Some(url.as_str()),
        };
        // Clearing join_url on an external session downgrades the
        // transport to none rather than leaving a broken external.
        let (transport_kind, join_url) = if join.is_none() && transport == Some("external") {
            ("none".to_string(), None)
        } else {
            validate_transport(transport, join)?
        };
        session.transport_kind = transport_kind;
        session.join_url = join_url;
    }
    req.presented_from.apply(&mut session.presented_from);
    req.presented_to.apply(&mut session.presented_to);
    validate_presented_range(session.presented_from, session.presented_to)?;
    let now = now_epoch_ms();
    let event = live_event(actor, meta, "live.updated", &session, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE live_sessions SET title = ?, description = ?, scheduled_at = ?, \
         transport_kind = ?, join_url = ?, presented_from = ?, presented_to = ?, \
         updated_at = ? WHERE id = ? AND status = 'scheduled' AND deleted_at IS NULL",
    )
    .bind(&session.title)
    .bind(&session.description)
    .bind(session.scheduled_at)
    .bind(&session.transport_kind)
    .bind(&session.join_url)
    .bind(session.presented_from)
    .bind(session.presented_to)
    .bind(now)
    .bind(&session.id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    session.updated_at = now;
    to_view(db, actor, session).await
}

/// Lifecycle transition (host/admin only): `start` scheduled→live
/// (records the `live_started` social activity), `end` live→ended,
/// `cancel` scheduled→cancelled.
pub async fn transition_session(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
    action: &str,
) -> AppResult<LiveSessionView> {
    let mut session = require_viewable_session(db, actor, session_id).await?;
    if !actor.is_admin && session.host_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let now = now_epoch_ms();
    let (from, to, audit_action) = match action {
        "start" => ("scheduled", "live", "live.started"),
        "end" => ("live", "ended", "live.ended"),
        "cancel" => ("scheduled", "cancelled", "live.cancelled"),
        _ => return Err(AppError::validation_failed("live.invalid_action")),
    };
    if session.status != from {
        return Err(AppError::validation_failed("live.invalid_transition"));
    }
    let event = live_event(actor, meta, audit_action, &session, json!({}));
    let mut tx = db.pool().begin().await?;
    let updated = sqlx::query(
        "UPDATE live_sessions SET status = ?, \
         started_at = CASE WHEN ? = 'live' THEN ? ELSE started_at END, \
         ended_at = CASE WHEN ? IN ('ended', 'cancelled') THEN ? ELSE ended_at END, \
         updated_at = ? \
         WHERE id = ? AND status = ? AND deleted_at IS NULL",
    )
    .bind(to)
    .bind(to)
    .bind(now)
    .bind(to)
    .bind(now)
    .bind(now)
    .bind(&session.id)
    .bind(from)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(AppError::validation_failed("live.invalid_transition"));
    }
    if to == "live" {
        // Host is present from the start.
        sqlx::query(
            "UPDATE live_participants SET left_at = NULL \
             WHERE session_id = ? AND user_id = ?",
        )
        .bind(&session.id)
        .bind(&session.host_id)
        .execute(&mut *tx)
        .await?;
        // One social activity; walls distribute this single row.
        let mut activity = NewActivity::new(&session.host_id, ActivityType::LiveStarted)
            .target("live_session", &session.id);
        activity = match session.node_kind.as_str() {
            "library" => activity.library(&session.node_id),
            kind => activity.node(kind, &session.node_id),
        };
        super::feed::record(&mut tx, &activity).await?;
        // Notify host followers and file followers (B-09).
        super::notifications::notify_followers(
            &mut tx,
            "user",
            &session.host_id,
            &session.host_id,
            super::notifications::NotificationKind::LiveStarted,
            "live_session",
            &session.id,
        )
        .await?;
        if session.node_kind == "file" {
            super::notifications::notify_followers(
                &mut tx,
                "file",
                &session.node_id,
                &session.host_id,
                super::notifications::NotificationKind::LiveStarted,
                "live_session",
                &session.id,
            )
            .await?;
        }
        if session.node_kind == "library" {
            super::notifications::notify_followers(
                &mut tx,
                "library",
                &session.node_id,
                &session.host_id,
                super::notifications::NotificationKind::LiveStarted,
                "live_session",
                &session.id,
            )
            .await?;
        }
    }
    if to == "ended" || to == "cancelled" {
        sqlx::query(
            "UPDATE live_participants SET left_at = ? \
             WHERE session_id = ? AND left_at IS NULL",
        )
        .bind(now)
        .bind(&session.id)
        .execute(&mut *tx)
        .await?;
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    session.status = to.to_string();
    if to == "live" {
        session.started_at = Some(now);
    }
    if to == "ended" || to == "cancelled" {
        session.ended_at = Some(now);
    }
    session.updated_at = now;
    to_view(db, actor, session).await
}

/// Soft-delete a session (host/admin only).
pub async fn delete_session(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
) -> AppResult<()> {
    let session = require_viewable_session(db, actor, session_id).await?;
    if !actor.is_admin && session.host_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let now = now_epoch_ms();
    let event = live_event(actor, meta, "live.deleted", &session, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE live_sessions SET deleted_at = ?, updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(now)
        .bind(&session.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// Join a scheduled or live session as a viewer. Idempotent.
/// Joining grants no content access (plan §7.3).
pub async fn join_session(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
) -> AppResult<LiveSessionView> {
    actor.require_authenticated()?;
    let session = require_viewable_session(db, actor, session_id).await?;
    if !matches!(session.status.as_str(), "scheduled" | "live") {
        return Err(AppError::validation_failed("live.not_joinable"));
    }
    let now = now_epoch_ms();
    let event = live_event(actor, meta, "live.joined", &session, json!({}));
    let mut tx = db.pool().begin().await?;
    let changed = sqlx::query(
        "INSERT INTO live_participants (session_id, user_id, role, joined_at) \
         VALUES (?, ?, 'viewer', ?) \
         ON CONFLICT(session_id, user_id) DO UPDATE SET left_at = NULL \
         WHERE live_participants.left_at IS NOT NULL",
    )
    .bind(&session.id)
    .bind(&actor.user_id)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    to_view(db, actor, session).await
}

/// Leave a session. The host ends the session instead of leaving.
pub async fn leave_session(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
) -> AppResult<LiveSessionView> {
    let session = require_viewable_session(db, actor, session_id).await?;
    if session.host_id == actor.user_id {
        return Err(AppError::validation_failed("live.host_cannot_leave"));
    }
    let now = now_epoch_ms();
    let event = live_event(actor, meta, "live.left", &session, json!({}));
    let mut tx = db.pool().begin().await?;
    let changed = sqlx::query(
        "UPDATE live_participants SET left_at = ? \
         WHERE session_id = ? AND user_id = ? AND left_at IS NULL",
    )
    .bind(now)
    .bind(&session.id)
    .bind(&actor.user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    to_view(db, actor, session).await
}

/// Post a discussion message. Live sessions only, current
/// participants (host included) only.
pub async fn create_message(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
    req: &CreateLiveMessageRequest,
) -> AppResult<LiveMessageView> {
    actor.require_authenticated()?;
    let session = require_viewable_session(db, actor, session_id).await?;
    // Comment capability on the presented content (B-03).
    super::require_associated_capability(
        db,
        actor,
        &session.node_kind,
        &session.node_id,
        Capability::Comment,
    )
    .await?;
    if session.status != "live" {
        return Err(AppError::validation_failed("live.not_live"));
    }
    let is_participant: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM live_participants \
         WHERE session_id = ? AND user_id = ? AND left_at IS NULL)",
    )
    .bind(&session.id)
    .bind(&actor.user_id)
    .fetch_one(db.pool())
    .await?;
    if !is_participant {
        return Err(AppError::Forbidden);
    }
    let body = req.body.trim();
    if body.is_empty() || body.chars().count() > LIVE_MESSAGE_MAX_CHARS {
        return Err(AppError::validation_failed("live.invalid_message"));
    }
    let now = now_epoch_ms();
    let message_id = Id::new().to_string();
    let event = live_event(
        actor,
        meta,
        "live.message_posted",
        &session,
        json!({ "message_id": message_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO live_messages (id, session_id, author_id, body, created_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&message_id)
    .bind(&session.id)
    .bind(&actor.user_id)
    .bind(body)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    let author_row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(&actor.user_id)
            .fetch_optional(db.pool())
            .await?;
    let (author_name, author_avatar_url) = match author_row {
        Some((name, hash)) => (name, super::avatar_url(&actor.user_id, hash.as_deref())),
        None => (String::new(), None),
    };
    Ok(LiveMessageView {
        id: message_id,
        session_id: session.id,
        author_id: actor.user_id.clone(),
        author_name,
        author_avatar_url,
        body: body.to_string(),
        created_at: now,
    })
}

/// List session messages, oldest first (chat order). Anyone who
/// can view the session may read its discussion.
pub async fn list_messages(
    db: &Db,
    actor: &Actor,
    session_id: &str,
    limit: i64,
) -> AppResult<Vec<LiveMessageView>> {
    Ok(list_messages_page(db, actor, session_id, None, limit)
        .await?
        .items)
}

/// Cursor-paginated session messages (B-08), oldest first.
pub async fn list_messages_page(
    db: &Db,
    actor: &Actor,
    session_id: &str,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<LiveMessageView>> {
    let session = require_viewable_session(db, actor, session_id).await?;
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(
        "SELECT m.id, m.author_id, u.display_name, u.avatar_blob_hash, m.body, m.created_at \
         FROM live_messages m JOIN users u ON u.id = m.author_id \
         WHERE m.session_id = ",
    );
    query.push_bind(session.id.clone());
    query.push(" AND m.deleted_at IS NULL");
    if let Some(cursor) = &cursor {
        query.push(" AND (m.created_at > ");
        query.push_bind(cursor.created_at_ms);
        query.push(" OR (m.created_at = ");
        query.push_bind(cursor.created_at_ms);
        query.push(" AND m.id > ");
        query.push_bind(cursor.id.clone());
        query.push("))");
    }
    query.push(" ORDER BY m.created_at ASC, m.id ASC LIMIT ");
    query.push_bind(page_size as i64 + 1);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(String, String, String, Option<String>, String, i64)> =
        query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.5, row.0.clone()));
    Ok(Page {
        items: page
            .items
            .into_iter()
            .map(
                |(id, author_id, author_name, hash, body, created_at)| LiveMessageView {
                    author_avatar_url: super::avatar_url(&author_id, hash.as_deref()),
                    id,
                    session_id: session.id.clone(),
                    author_id,
                    author_name,
                    body,
                    created_at,
                },
            )
            .collect(),
        next_page_token: page.next_page_token,
    })
}

/// Delete a session message (author or admin).
pub async fn delete_message(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    session_id: &str,
    message_id: &str,
) -> AppResult<()> {
    let session = require_viewable_session(db, actor, session_id).await?;
    let author_id: Option<String> = sqlx::query_scalar(
        "SELECT author_id FROM live_messages \
         WHERE id = ? AND session_id = ? AND deleted_at IS NULL",
    )
    .bind(message_id)
    .bind(&session.id)
    .fetch_optional(db.pool())
    .await?;
    let author_id = author_id.ok_or(AppError::NotFound)?;
    if !actor.is_admin && author_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let event = live_event(
        actor,
        meta,
        "live.message_deleted",
        &session,
        json!({ "message_id": message_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE live_messages SET deleted_at = ? WHERE id = ?")
        .bind(now_epoch_ms())
        .bind(message_id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::libraries::{CreateLibraryRequest, create_library};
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

    fn create_req(node_kind: &str, node_id: &str) -> CreateLiveSessionRequest {
        CreateLiveSessionRequest {
            title: "Reading chapter 3".to_string(),
            description: String::new(),
            node_kind: node_kind.to_string(),
            node_id: node_id.to_string(),
            scheduled_at: None,
            transport_kind: None,
            join_url: None,
            presented_from: Some(40),
            presented_to: Some(55),
        }
    }

    #[tokio::test]
    async fn lifecycle_records_one_activity_and_counts_viewers() {
        let db = test_db().await;
        seed_user(&db, "host-1").await;
        seed_user(&db, "viewer-1").await;
        seed_file(&db, "host-1", "file-1", "public").await;
        let host = Actor::new("host-1", false);
        let viewer = Actor::new("viewer-1", false);
        let meta = RequestMeta::default();

        let session = create_session(&db, &host, &meta, &create_req("file", "file-1"))
            .await
            .expect("create");
        assert_eq!(session.status, "scheduled");
        assert_eq!(session.viewer_count, 1, "host is a participant");

        // Cannot end or message before going live.
        assert!(
            transition_session(&db, &host, &meta, &session.id, "end")
                .await
                .is_err()
        );
        assert!(
            create_message(
                &db,
                &host,
                &meta,
                &session.id,
                &CreateLiveMessageRequest {
                    body: "early".to_string()
                }
            )
            .await
            .is_err()
        );

        let live = transition_session(&db, &host, &meta, &session.id, "start")
            .await
            .expect("start");
        assert_eq!(live.status, "live");
        assert!(live.started_at.is_some());
        // Double start is an invalid transition.
        assert!(
            transition_session(&db, &host, &meta, &session.id, "start")
                .await
                .is_err()
        );

        let joined = join_session(&db, &viewer, &meta, &session.id)
            .await
            .expect("join");
        assert_eq!(joined.viewer_count, 2);
        assert!(joined.is_participant);
        // Idempotent re-join.
        let rejoined = join_session(&db, &viewer, &meta, &session.id)
            .await
            .expect("rejoin");
        assert_eq!(rejoined.viewer_count, 2);

        create_message(
            &db,
            &viewer,
            &meta,
            &session.id,
            &CreateLiveMessageRequest {
                body: "great page".to_string(),
            },
        )
        .await
        .expect("message");
        let messages = list_messages(&db, &host, &session.id, 50)
            .await
            .expect("list messages");
        assert_eq!(messages.len(), 1);

        let left = leave_session(&db, &viewer, &meta, &session.id)
            .await
            .expect("leave");
        assert_eq!(left.viewer_count, 1);
        // Host cannot leave; must end.
        assert!(leave_session(&db, &host, &meta, &session.id).await.is_err());

        let ended = transition_session(&db, &host, &meta, &session.id, "end")
            .await
            .expect("end");
        assert_eq!(ended.status, "ended");
        assert_eq!(ended.viewer_count, 0, "ending clears presence");

        let activities: Vec<String> = sqlx::query_scalar(
            "SELECT activity_type FROM social_activities WHERE target_kind = 'live_session'",
        )
        .fetch_all(db.pool())
        .await
        .expect("activities");
        assert_eq!(activities, vec!["live_started".to_string()]);
    }

    #[tokio::test]
    async fn visibility_follows_content_and_never_grants_file_access() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-selected", "selected").await;
        seed_file(&db, "owner-1", "file-public", "public").await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        // Session around a Selected file: invisible to outsiders,
        // and outsiders cannot host around content they can't read.
        let secret = create_session(&db, &owner, &meta, &create_req("file", "file-selected"))
            .await
            .expect("create selected session");
        transition_session(&db, &owner, &meta, &secret.id, "start")
            .await
            .expect("start");
        assert!(get_session(&db, &outsider, &secret.id).await.is_err());
        assert!(
            join_session(&db, &outsider, &meta, &secret.id)
                .await
                .is_err()
        );
        assert!(
            create_session(&db, &outsider, &meta, &create_req("file", "file-selected"))
                .await
                .is_err()
        );
        let listed = list_sessions(&db, &outsider, Some("live"), None, None, 50)
            .await
            .expect("list");
        assert!(listed.is_empty(), "selected session must not list");

        // Session around a Public file: anyone may watch and join,
        // but joining grants no download (plan §7.3 acceptance).
        let open = create_session(&db, &owner, &meta, &create_req("file", "file-public"))
            .await
            .expect("create public session");
        transition_session(&db, &owner, &meta, &open.id, "start")
            .await
            .expect("start public");
        join_session(&db, &outsider, &meta, &open.id)
            .await
            .expect("join public");
        assert!(
            permissions::can(
                &db,
                Some(&outsider),
                "file",
                "file-public",
                Capability::Read
            )
            .await
            .expect("read check"),
            "public read comes from the sharing mode, not the session"
        );
        assert!(
            !permissions::can(
                &db,
                Some(&outsider),
                "file",
                "file-public",
                Capability::Download
            )
            .await
            .expect("download check"),
            "attending a session must not grant download"
        );
        // And the Selected file stays unreadable throughout.
        assert!(
            !permissions::can(
                &db,
                Some(&outsider),
                "file",
                "file-selected",
                Capability::Read
            )
            .await
            .expect("selected read check")
        );
    }

    #[tokio::test]
    async fn library_session_visibility_and_transport_validation() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "outsider-1").await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let library = create_library(
            &db,
            &owner,
            &meta,
            &CreateLibraryRequest {
                name: "Secret Lib".to_string(),
                description: String::new(),
                visibility: Some("members".to_string()),
                membership_policy: None,
            },
        )
        .await
        .expect("library");
        let session = create_session(&db, &owner, &meta, &create_req("library", &library.id))
            .await
            .expect("library session");
        assert!(
            get_session(&db, &outsider, &session.id).await.is_err(),
            "members-only library session hidden from outsiders"
        );

        // Transport seam validation.
        let mut req = create_req("library", &library.id);
        req.transport_kind = Some("external".to_string());
        assert!(
            create_session(&db, &owner, &meta, &req).await.is_err(),
            "external transport requires a join URL"
        );
        req.join_url = Some("http://insecure.example/room".to_string());
        assert!(
            create_session(&db, &owner, &meta, &req).await.is_err(),
            "join URL must be https"
        );
        req.join_url = Some("https://meet.example/room".to_string());
        let external = create_session(&db, &owner, &meta, &req)
            .await
            .expect("external session");
        assert_eq!(external.transport_kind, "external");
        assert_eq!(
            external.join_url.as_deref(),
            Some("https://meet.example/room")
        );

        // Presented range validation.
        let mut req = create_req("library", &library.id);
        req.presented_from = Some(60);
        req.presented_to = Some(50);
        assert!(create_session(&db, &owner, &meta, &req).await.is_err());
    }

    #[tokio::test]
    async fn tri_state_update_clears_optional_fields() {
        let db = test_db().await;
        seed_user(&db, "owner").await;
        seed_file(&db, "owner", "file-1", "public").await;
        let owner = Actor::new("owner", false);
        let meta = RequestMeta::default();
        let mut req = create_req("file", "file-1");
        req.scheduled_at = Some(now_epoch_ms() + 3_600_000);
        req.transport_kind = Some("external".to_string());
        req.join_url = Some("https://meet.example.com/room".to_string());
        let session = create_session(&db, &owner, &meta, &req)
            .await
            .expect("create session");
        assert!(session.scheduled_at.is_some());
        assert!(session.join_url.is_some());

        // Explicit null clears scheduled_at, presented range and
        // join_url (downgrading transport); absent leaves the rest.
        let update: UpdateLiveSessionRequest = serde_json::from_value(serde_json::json!({
            "scheduled_at": null,
            "presented_from": null,
            "presented_to": null,
            "join_url": null
        }))
        .expect("tri-state deserialize");
        let updated = update_session(&db, &owner, &meta, &session.id, &update)
            .await
            .expect("tri-state update");
        assert!(updated.scheduled_at.is_none());
        assert!(updated.presented_from.is_none());
        assert!(updated.presented_to.is_none());
        assert!(updated.join_url.is_none());
        assert_eq!(updated.transport_kind, "none");
        assert_eq!(updated.title, session.title);

        // Clearing a non-nullable field is a validation error.
        let bad: UpdateLiveSessionRequest =
            serde_json::from_value(serde_json::json!({ "title": null })).expect("deserialize");
        assert!(
            update_session(&db, &owner, &meta, &session.id, &bad)
                .await
                .is_err()
        );
    }
}
