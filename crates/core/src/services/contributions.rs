//! Contributions & distribution-rights declarations (Khetm
//! Stage 4; master plan §7.5, §10; design contract in
//! `docs/architecture/contributions.md`).
//!
//! A contribution is a useful addition related to content —
//! additional source, correction, translation, supporting
//! document, updated version, research note — associated with one
//! file, folder, or library. It retains its author and provenance
//! (original author, source note, optional attachment reference,
//! optional exact version link) and is never confused with
//! ownership of the original: contributing changes no ownership,
//! sharing mode, or permission (Stage 4 acceptance).
//!
//! Visibility follows the associated content, like live sessions
//! and debates; invisible contributions answer `NotFound`.
//! Attachments must be owned by the contributor or Public (the
//! post-attachment rule), and are omitted from views when the
//! caller cannot read them.
//!
//! Rights declarations distinguish owner / original author /
//! uploader / authorized distributor (§10): one current
//! declaration per file/folder, written by the node owner or an
//! admin, readable by anyone who can read the node (attribution
//! display). A declaration is attribution data, not a legal
//! determination; disputes go through reports/moderation.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, Capability, SharingMode};
use crate::types::{Cursor, Id, Page, PatchField};

use super::feed::{ActivityType, NewActivity};
use super::live::require_associable_content;
use super::posts::{ATTACHMENT_COLUMNS, AttachmentView, attachment_view};
use super::{Actor, RequestMeta};

/// Contribution kinds (plan §7.5 examples).
pub const CONTRIBUTION_KINDS: [&str; 7] = [
    "source",
    "correction",
    "translation",
    "supporting_document",
    "updated_version",
    "research_note",
    "other",
];
/// Rights-declaration bases (plan §10 roles).
pub const RIGHTS_BASES: [&str; 4] = ["owner", "author", "authorized_distributor", "unknown"];
/// Maximum contribution title length, in characters.
pub const CONTRIBUTION_TITLE_MAX_CHARS: usize = 200;
/// Maximum contribution body length, in characters.
pub const CONTRIBUTION_BODY_MAX_CHARS: usize = 10000;
/// Maximum provenance/license note length, in characters.
pub const PROVENANCE_MAX_CHARS: usize = 500;

/// One contribution, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct ContributionView {
    pub id: String,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub kind: String,
    pub title: String,
    pub body: String,
    /// `file` | `folder` | `library`.
    pub node_kind: String,
    pub node_id: String,
    /// Attached file reference, when the caller can read it.
    pub attachment: Option<AttachmentView>,
    /// Exact file version this contribution describes, when set.
    pub version_id: Option<String>,
    /// Provenance: who originally authored the contributed work.
    pub original_author: String,
    /// Provenance: where the contribution came from.
    pub source_note: String,
    /// `published` | `removed`.
    pub status: String,
    pub is_author: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Create-contribution request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateContributionRequest {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// `file` | `folder` | `library`.
    pub node_kind: String,
    pub node_id: String,
    pub attachment_file_id: Option<String>,
    pub version_id: Option<String>,
    #[serde(default)]
    pub original_author: String,
    #[serde(default)]
    pub source_note: String,
}

/// Update-contribution request body (author/admin). Tri-state
/// (B-12): absent = unchanged, explicit null = clear (body and
/// provenance fields; title cannot be cleared), value = set.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateContributionRequest {
    #[serde(default)]
    pub title: PatchField<String>,
    #[serde(default)]
    pub body: PatchField<String>,
    #[serde(default)]
    pub original_author: PatchField<String>,
    #[serde(default)]
    pub source_note: PatchField<String>,
}

/// One distribution-rights declaration.
#[derive(Debug, Clone, Serialize)]
pub struct RightsDeclarationView {
    pub node_kind: String,
    pub node_id: String,
    pub declared_by: String,
    pub declared_by_name: String,
    /// `owner` | `author` | `authorized_distributor` | `unknown`.
    pub basis: String,
    pub original_author: String,
    pub license_note: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Set-rights-declaration request body.
#[derive(Debug, Clone, Deserialize)]
pub struct SetRightsDeclarationRequest {
    pub basis: String,
    #[serde(default)]
    pub original_author: String,
    #[serde(default)]
    pub license_note: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct ContributionRow {
    pub id: String,
    pub author_id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub node_kind: String,
    pub node_id: String,
    pub attachment_file_id: Option<String>,
    pub version_id: Option<String>,
    pub original_author: String,
    pub source_note: String,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
}

pub(crate) const CONTRIBUTION_COLUMNS: &str = "id, author_id, kind, title, body, node_kind, \
    node_id, attachment_file_id, version_id, original_author, source_note, status, \
    created_at, updated_at, deleted_at";

fn contribution_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    contribution: &ContributionRow,
    details: serde_json::Value,
) -> ActivityEvent {
    ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some("contribution".to_string()),
        target_id: Some(contribution.id.clone()),
        file_id: if contribution.node_kind == "file" {
            Some(contribution.node_id.clone())
        } else {
            None
        },
        outcome: Outcome::Success,
        file_name_snapshot: None,
        file_path_snapshot: None,
        version_id: contribution.version_id.clone(),
        details,
        correlation_id: meta.correlation_id.clone(),
    }
}

fn validate_title(title: &str) -> AppResult<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() || trimmed.chars().count() > CONTRIBUTION_TITLE_MAX_CHARS {
        return Err(AppError::validation_failed("contribution.invalid_title"));
    }
    Ok(trimmed.to_string())
}

fn validate_body(body: &str) -> AppResult<String> {
    let trimmed = body.trim();
    if trimmed.chars().count() > CONTRIBUTION_BODY_MAX_CHARS {
        return Err(AppError::validation_failed("contribution.invalid_body"));
    }
    Ok(trimmed.to_string())
}

fn validate_provenance(value: &str, key: &'static str) -> AppResult<String> {
    let trimmed = value.trim();
    if trimmed.chars().count() > PROVENANCE_MAX_CHARS {
        return Err(AppError::validation_failed(key));
    }
    Ok(trimmed.to_string())
}

/// Whether the caller may see this contribution: author/admin, or
/// the associated content is readable/visible. Removed/deleted
/// contributions are hidden from everyone but admins (moderation
/// visibility); the author sees the removal state via `status`
/// only while published — removal is a moderation outcome, and
/// hiding it prevents probing.
pub(crate) async fn can_view_contribution(
    db: &Db,
    actor: &Actor,
    contribution: &ContributionRow,
) -> AppResult<bool> {
    if contribution.deleted_at.is_some() {
        return Ok(false);
    }
    if contribution.status == "removed" {
        return Ok(actor.is_admin);
    }
    if actor.is_admin || contribution.author_id == actor.user_id {
        return Ok(true);
    }
    match contribution.node_kind.as_str() {
        "library" => Ok(
            super::libraries::get_library(db, actor, &contribution.node_id)
                .await
                .is_ok(),
        ),
        kind => {
            permissions::can(
                db,
                Some(actor),
                kind,
                &contribution.node_id,
                Capability::Read,
            )
            .await
        }
    }
}

pub(crate) async fn load_contribution(
    db: &Db,
    contribution_id: &str,
) -> AppResult<Option<ContributionRow>> {
    // Column list is a compile-time constant; AssertSqlSafe
    // records that audit (same pattern as services/activity.rs).
    let sql = format!("SELECT {CONTRIBUTION_COLUMNS} FROM contributions WHERE id = ?");
    let row: Option<ContributionRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
        .bind(contribution_id)
        .fetch_optional(db.pool())
        .await?;
    Ok(row)
}

pub(crate) async fn require_viewable_contribution(
    db: &Db,
    actor: &Actor,
    contribution_id: &str,
) -> AppResult<ContributionRow> {
    let contribution = load_contribution(db, contribution_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if !can_view_contribution(db, actor, &contribution).await? {
        return Err(AppError::NotFound);
    }
    Ok(contribution)
}

async fn to_view(
    db: &Db,
    actor: &Actor,
    contribution: ContributionRow,
) -> AppResult<ContributionView> {
    let author_row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(&contribution.author_id)
            .fetch_optional(db.pool())
            .await?;
    let (author_name, author_avatar_url) = match author_row {
        Some((name, hash)) => (
            name,
            super::avatar_url(&contribution.author_id, hash.as_deref()),
        ),
        None => (String::new(), None),
    };
    let attachment = match &contribution.attachment_file_id {
        Some(file_id) => {
            let sql = format!(
                "SELECT {ATTACHMENT_COLUMNS} FROM files f \
                 LEFT JOIN versions v ON v.id = f.current_version_id \
                 WHERE f.id = ? AND f.is_deleted = 0 AND f.is_blocked = 0"
            );
            #[allow(clippy::type_complexity)]
            let row: Option<(
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                Option<i64>,
                String,
                i64,
                Option<i64>,
            )> = sqlx::query_as(sqlx::AssertSqlSafe(sql.as_str()))
                .bind(file_id)
                .fetch_optional(db.pool())
                .await?;
            match row {
                Some((fid, name, mode, owner, mime, cat, size, status, artwork, pages))
                    if permissions::can(db, Some(actor), "file", file_id, Capability::Read)
                        .await? =>
                {
                    Some(attachment_view(
                        fid, name, &mode, owner, mime, cat, size, status, artwork, pages,
                    )?)
                }
                _ => None,
            }
        }
        None => None,
    };
    Ok(ContributionView {
        is_author: contribution.author_id == actor.user_id && !actor.is_anonymous,
        author_name,
        author_avatar_url,
        attachment,
        id: contribution.id,
        author_id: contribution.author_id,
        kind: contribution.kind,
        title: contribution.title,
        body: contribution.body,
        node_kind: contribution.node_kind,
        node_id: contribution.node_id,
        version_id: contribution.version_id,
        original_author: contribution.original_author,
        source_note: contribution.source_note,
        status: contribution.status,
        created_at: contribution.created_at,
        updated_at: contribution.updated_at,
    })
}

/// Validate an attachment file: exists, live, not blocked, and
/// either owned by the contributor or Public (same rule as post
/// attachments).
async fn validate_attachment(db: &Db, actor: &Actor, file_id: &str) -> AppResult<()> {
    let row: Option<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT owner_id, sharing_mode, is_blocked, is_deleted FROM files WHERE id = ?",
    )
    .bind(file_id)
    .fetch_optional(db.pool())
    .await?;
    let (owner_id, mode, is_blocked, is_deleted) = row.ok_or(AppError::NotFound)?;
    if is_deleted != 0 || is_blocked != 0 {
        return Err(AppError::NotFound);
    }
    if owner_id != actor.user_id && mode != SharingMode::Public.as_str() && !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// Contribute to content the author can read/see. Records the
/// `contribution_created` social activity. Ownership of the
/// original is untouched.
pub async fn create_contribution(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreateContributionRequest,
) -> AppResult<ContributionView> {
    actor.require_authenticated()?;
    if !CONTRIBUTION_KINDS.contains(&req.kind.as_str()) {
        return Err(AppError::validation_failed("contribution.invalid_kind"));
    }
    let title = validate_title(&req.title)?;
    let body = validate_body(&req.body)?;
    let original_author =
        validate_provenance(&req.original_author, "contribution.invalid_provenance")?;
    let source_note = validate_provenance(&req.source_note, "contribution.invalid_provenance")?;
    require_associable_content(
        db,
        actor,
        &req.node_kind,
        &req.node_id,
        "contribution.invalid_node_kind",
    )
    .await?;
    if let Some(file_id) = &req.attachment_file_id {
        validate_attachment(db, actor, file_id).await?;
    }
    if let Some(version_id) = &req.version_id {
        // The version must belong to the associated file.
        if req.node_kind != "file" {
            return Err(AppError::validation_failed("contribution.invalid_version"));
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM versions WHERE id = ? AND file_id = ?)",
        )
        .bind(version_id)
        .bind(&req.node_id)
        .fetch_one(db.pool())
        .await?;
        if !exists {
            return Err(AppError::validation_failed("contribution.invalid_version"));
        }
    }
    let now = now_epoch_ms();
    let contribution = ContributionRow {
        id: Id::new().to_string(),
        author_id: actor.user_id.clone(),
        kind: req.kind.clone(),
        title,
        body,
        node_kind: req.node_kind.clone(),
        node_id: req.node_id.clone(),
        attachment_file_id: req.attachment_file_id.clone(),
        version_id: req.version_id.clone(),
        original_author,
        source_note,
        status: "published".to_string(),
        created_at: now,
        updated_at: now,
        deleted_at: None,
    };
    let event = contribution_event(
        actor,
        meta,
        "contribution.created",
        &contribution,
        json!({ "kind": contribution.kind, "node_kind": contribution.node_kind,
                "node_id": contribution.node_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO contributions (id, author_id, kind, title, body, node_kind, node_id, \
         attachment_file_id, version_id, original_author, source_note, status, \
         created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'published', ?, ?)",
    )
    .bind(&contribution.id)
    .bind(&contribution.author_id)
    .bind(&contribution.kind)
    .bind(&contribution.title)
    .bind(&contribution.body)
    .bind(&contribution.node_kind)
    .bind(&contribution.node_id)
    .bind(&contribution.attachment_file_id)
    .bind(&contribution.version_id)
    .bind(&contribution.original_author)
    .bind(&contribution.source_note)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    let mut activity = NewActivity::new(&actor.user_id, ActivityType::ContributionCreated)
        .target("contribution", &contribution.id);
    activity = match contribution.node_kind.as_str() {
        "library" => activity.library(&contribution.node_id),
        kind => activity.node(kind, &contribution.node_id),
    };
    super::feed::record(&mut tx, &activity).await?;
    // Notify the content owner and file followers (B-09).
    let owner_id: Option<String> = match contribution.node_kind.as_str() {
        "file" => {
            sqlx::query_scalar("SELECT owner_id FROM files WHERE id = ?")
                .bind(&contribution.node_id)
                .fetch_optional(&mut *tx)
                .await?
        }
        "folder" => {
            sqlx::query_scalar("SELECT owner_id FROM folders WHERE id = ?")
                .bind(&contribution.node_id)
                .fetch_optional(&mut *tx)
                .await?
        }
        _ => {
            sqlx::query_scalar("SELECT owner_id FROM libraries WHERE id = ?")
                .bind(&contribution.node_id)
                .fetch_optional(&mut *tx)
                .await?
        }
    };
    if let Some(owner_id) = owner_id {
        super::notifications::notify_social(
            &mut tx,
            &owner_id,
            &actor.user_id,
            super::notifications::NotificationKind::ContributionCreated,
            "contribution",
            &contribution.id,
        )
        .await?;
    }
    if contribution.node_kind == "file" {
        super::notifications::notify_followers(
            &mut tx,
            "file",
            &contribution.node_id,
            &actor.user_id,
            super::notifications::NotificationKind::ContributionCreated,
            "contribution",
            &contribution.id,
        )
        .await?;
    }
    tx.commit().await?;
    to_view(db, actor, contribution).await
}

/// Fetch one viewable contribution.
pub async fn get_contribution(
    db: &Db,
    actor: &Actor,
    contribution_id: &str,
) -> AppResult<ContributionView> {
    let contribution = require_viewable_contribution(db, actor, contribution_id).await?;
    to_view(db, actor, contribution).await
}

/// List contributions the caller may see, newest first. Filters:
/// `node_kind`+`node_id`, `author_id`, `kind`. Visibility is
/// evaluated per candidate after a bounded overfetch.
pub async fn list_contributions(
    db: &Db,
    actor: &Actor,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    author_id: Option<&str>,
    kind: Option<&str>,
    limit: i64,
) -> AppResult<Vec<ContributionView>> {
    Ok(
        list_contributions_page(db, actor, node_kind, node_id, author_id, kind, None, limit)
            .await?
            .items,
    )
}

/// Cursor-paginated contributions (B-08), newest first, with
/// visibility-filtered batch scanning like post listing.
#[allow(clippy::too_many_arguments)]
pub async fn list_contributions_page(
    db: &Db,
    actor: &Actor,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    author_id: Option<&str>,
    kind: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<ContributionView>> {
    if let Some(kind) = kind
        && !CONTRIBUTION_KINDS.contains(&kind)
    {
        return Err(AppError::validation_failed("contribution.invalid_kind"));
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let mut scan: Option<Cursor> = cursor.map(Cursor::decode).transpose()?;
    let mut items: Vec<ContributionView> = Vec::new();
    let mut exhausted = false;
    for _ in 0..20 {
        if items.len() >= page_size {
            break;
        }
        let mut query = sqlx::QueryBuilder::new(format!(
            "SELECT {CONTRIBUTION_COLUMNS} FROM contributions \
             WHERE deleted_at IS NULL AND status = 'published'"
        ));
        if let (Some(kind), Some(id)) = (node_kind, node_id) {
            query.push(" AND node_kind = ");
            query.push_bind(kind.to_string());
            query.push(" AND node_id = ");
            query.push_bind(id.to_string());
        }
        if let Some(author_id) = author_id {
            query.push(" AND author_id = ");
            query.push_bind(author_id.to_string());
        }
        if let Some(kind) = kind {
            query.push(" AND kind = ");
            query.push_bind(kind.to_string());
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
        let rows: Vec<ContributionRow> = query.build_query_as().fetch_all(db.pool()).await?;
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
            if can_view_contribution(db, actor, &row).await? {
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

/// Update a contribution (author/admin only, published only).
pub async fn update_contribution(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    contribution_id: &str,
    req: &UpdateContributionRequest,
) -> AppResult<ContributionView> {
    let mut contribution = require_viewable_contribution(db, actor, contribution_id).await?;
    if !actor.is_admin && contribution.author_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    if contribution.status != "published" {
        return Err(AppError::validation_failed("contribution.not_published"));
    }
    match &req.title {
        PatchField::Absent => {}
        PatchField::Clear => {
            return Err(AppError::validation_failed("contribution.invalid_title"));
        }
        PatchField::Set(title) => contribution.title = validate_title(title)?,
    }
    match &req.body {
        PatchField::Absent => {}
        PatchField::Clear => contribution.body = String::new(),
        PatchField::Set(body) => contribution.body = validate_body(body)?,
    }
    match &req.original_author {
        PatchField::Absent => {}
        PatchField::Clear => contribution.original_author = String::new(),
        PatchField::Set(value) => {
            contribution.original_author =
                validate_provenance(value, "contribution.invalid_provenance")?;
        }
    }
    match &req.source_note {
        PatchField::Absent => {}
        PatchField::Clear => contribution.source_note = String::new(),
        PatchField::Set(value) => {
            contribution.source_note =
                validate_provenance(value, "contribution.invalid_provenance")?;
        }
    }
    let now = now_epoch_ms();
    let event = contribution_event(
        actor,
        meta,
        "contribution.updated",
        &contribution,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE contributions SET title = ?, body = ?, original_author = ?, \
         source_note = ?, updated_at = ? WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(&contribution.title)
    .bind(&contribution.body)
    .bind(&contribution.original_author)
    .bind(&contribution.source_note)
    .bind(now)
    .bind(&contribution.id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    contribution.updated_at = now;
    to_view(db, actor, contribution).await
}

/// Soft-delete a contribution (author/admin only).
pub async fn delete_contribution(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    contribution_id: &str,
) -> AppResult<()> {
    let contribution = require_viewable_contribution(db, actor, contribution_id).await?;
    if !actor.is_admin && contribution.author_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let now = now_epoch_ms();
    let event = contribution_event(
        actor,
        meta,
        "contribution.deleted",
        &contribution,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE contributions SET deleted_at = ?, updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(now)
        .bind(&contribution.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

// ---- Distribution-rights declarations (plan §10) ----

/// Node owner lookup for rights declarations (file/folder only).
async fn node_owner(db: &Db, node_kind: &str, node_id: &str) -> AppResult<Option<String>> {
    let owner: Option<String> = match node_kind {
        "file" => {
            sqlx::query_scalar("SELECT owner_id FROM files WHERE id = ? AND is_deleted = 0")
                .bind(node_id)
                .fetch_optional(db.pool())
                .await?
        }
        "folder" => {
            sqlx::query_scalar("SELECT owner_id FROM folders WHERE id = ? AND is_deleted = 0")
                .bind(node_id)
                .fetch_optional(db.pool())
                .await?
        }
        _ => return Err(AppError::validation_failed("rights.invalid_node_kind")),
    };
    Ok(owner)
}

/// Set (or replace) the current rights declaration for a node.
/// Node owner or admin only — the declaration states the basis on
/// which the owner distributes the content.
pub async fn set_rights_declaration(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    node_kind: &str,
    node_id: &str,
    req: &SetRightsDeclarationRequest,
) -> AppResult<RightsDeclarationView> {
    if !RIGHTS_BASES.contains(&req.basis.as_str()) {
        return Err(AppError::validation_failed("rights.invalid_basis"));
    }
    let original_author = validate_provenance(&req.original_author, "rights.invalid_provenance")?;
    let license_note = validate_provenance(&req.license_note, "rights.invalid_provenance")?;
    let owner_id = node_owner(db, node_kind, node_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if !actor.is_admin && owner_id != actor.user_id {
        return Err(AppError::Forbidden);
    }
    let now = now_epoch_ms();
    let event = ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: "rights.declared".to_string(),
        target_type: Some(node_kind.to_string()),
        target_id: Some(node_id.to_string()),
        file_id: if node_kind == "file" {
            Some(node_id.to_string())
        } else {
            None
        },
        outcome: Outcome::Success,
        file_name_snapshot: None,
        file_path_snapshot: None,
        version_id: None,
        details: json!({ "basis": req.basis }),
        correlation_id: meta.correlation_id.clone(),
    };
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO rights_declarations (node_kind, node_id, declared_by, basis, \
         original_author, license_note, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(node_kind, node_id) DO UPDATE SET \
           declared_by = excluded.declared_by, basis = excluded.basis, \
           original_author = excluded.original_author, \
           license_note = excluded.license_note, \
           updated_at = excluded.updated_at",
    )
    .bind(node_kind)
    .bind(node_id)
    .bind(&actor.user_id)
    .bind(&req.basis)
    .bind(&original_author)
    .bind(&license_note)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    get_rights_declaration(db, actor, node_kind, node_id)
        .await?
        .ok_or(AppError::NotFound)
}

/// Read the current rights declaration for a node. Anyone who can
/// read the node may see its attribution; `Ok(None)` when no
/// declaration exists. Invisible nodes answer `NotFound`.
pub async fn get_rights_declaration(
    db: &Db,
    actor: &Actor,
    node_kind: &str,
    node_id: &str,
) -> AppResult<Option<RightsDeclarationView>> {
    if node_owner(db, node_kind, node_id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    if !permissions::can(db, Some(actor), node_kind, node_id, Capability::Read).await? {
        return Err(AppError::NotFound);
    }
    let row: Option<(String, String, String, String, String, i64, i64)> = sqlx::query_as(
        "SELECT d.declared_by, u.display_name, d.basis, d.original_author, \
         d.license_note, d.created_at, d.updated_at \
         FROM rights_declarations d JOIN users u ON u.id = d.declared_by \
         WHERE d.node_kind = ? AND d.node_id = ?",
    )
    .bind(node_kind)
    .bind(node_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row.map(
        |(
            declared_by,
            declared_by_name,
            basis,
            original_author,
            license_note,
            created_at,
            updated_at,
        )| {
            RightsDeclarationView {
                node_kind: node_kind.to_string(),
                node_id: node_id.to_string(),
                declared_by,
                declared_by_name,
                basis,
                original_author,
                license_note,
                created_at,
                updated_at,
            }
        },
    ))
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
    async fn contribution_preserves_provenance_and_ownership() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "scholar-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-1", "public").await;
        seed_file(&db, "scholar-1", "file-translation", "private").await;
        let owner = Actor::new("owner-1", false);
        let scholar = Actor::new("scholar-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let contribution = create_contribution(
            &db,
            &scholar,
            &meta,
            &CreateContributionRequest {
                kind: "translation".to_string(),
                title: "Arabic translation of chapter 1".to_string(),
                body: "Notes on terminology.".to_string(),
                node_kind: "file".to_string(),
                node_id: "file-1".to_string(),
                attachment_file_id: Some("file-translation".to_string()),
                version_id: None,
                original_author: "Original Author".to_string(),
                source_note: "Translated from the 1962 edition".to_string(),
            },
        )
        .await
        .expect("contribute");
        assert_eq!(contribution.original_author, "Original Author");
        assert_eq!(contribution.author_id, "scholar-1");
        // Author sees own private attachment; outsider does not.
        assert!(contribution.attachment.is_some());
        let seen = get_contribution(&db, &outsider, &contribution.id)
            .await
            .expect("outsider view");
        assert!(seen.attachment.is_none(), "private attachment hidden");

        // Ownership and sharing of the original are untouched.
        let (file_owner, mode): (String, String) =
            sqlx::query_as("SELECT owner_id, sharing_mode FROM files WHERE id = 'file-1'")
                .fetch_one(db.pool())
                .await
                .expect("file row");
        assert_eq!(file_owner, "owner-1");
        assert_eq!(mode, "public");

        // Cannot attach someone else's Selected file.
        seed_file(&db, "owner-1", "file-selected", "selected").await;
        assert!(
            create_contribution(
                &db,
                &scholar,
                &meta,
                &CreateContributionRequest {
                    kind: "source".to_string(),
                    title: "sneak".to_string(),
                    body: String::new(),
                    node_kind: "file".to_string(),
                    node_id: "file-1".to_string(),
                    attachment_file_id: Some("file-selected".to_string()),
                    version_id: None,
                    original_author: String::new(),
                    source_note: String::new(),
                },
            )
            .await
            .is_err()
        );

        let activities: Vec<String> = sqlx::query_scalar(
            "SELECT activity_type FROM social_activities WHERE target_kind = 'contribution'",
        )
        .fetch_all(db.pool())
        .await
        .expect("activities");
        assert_eq!(activities, vec!["contribution_created".to_string()]);
        let _ = owner;
    }

    #[tokio::test]
    async fn visibility_follows_content_and_rights_declaration() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-selected", "selected").await;
        seed_file(&db, "owner-1", "file-public", "public").await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let contribution = create_contribution(
            &db,
            &owner,
            &meta,
            &CreateContributionRequest {
                kind: "correction".to_string(),
                title: "Errata".to_string(),
                body: "Page 12 typo.".to_string(),
                node_kind: "file".to_string(),
                node_id: "file-selected".to_string(),
                attachment_file_id: None,
                version_id: None,
                original_author: String::new(),
                source_note: String::new(),
            },
        )
        .await
        .expect("contribute");
        assert!(
            get_contribution(&db, &outsider, &contribution.id)
                .await
                .is_err(),
            "selected-content contribution hidden from outsiders"
        );

        // Rights: only the owner declares; readers see attribution.
        assert!(
            set_rights_declaration(
                &db,
                &outsider,
                &meta,
                "file",
                "file-public",
                &SetRightsDeclarationRequest {
                    basis: "owner".to_string(),
                    original_author: String::new(),
                    license_note: String::new(),
                },
            )
            .await
            .is_err()
        );
        let declaration = set_rights_declaration(
            &db,
            &owner,
            &meta,
            "file",
            "file-public",
            &SetRightsDeclarationRequest {
                basis: "authorized_distributor".to_string(),
                original_author: "Original Author".to_string(),
                license_note: "Distributed with permission".to_string(),
            },
        )
        .await
        .expect("declare");
        assert_eq!(declaration.basis, "authorized_distributor");
        let seen = get_rights_declaration(&db, &outsider, "file", "file-public")
            .await
            .expect("read declaration")
            .expect("declaration exists");
        assert_eq!(seen.original_author, "Original Author");
        // No declaration yet on the selected file, and outsiders
        // cannot even probe it.
        assert!(
            get_rights_declaration(&db, &outsider, "file", "file-selected")
                .await
                .is_err()
        );
        assert!(
            get_rights_declaration(&db, &owner, "file", "file-selected")
                .await
                .expect("owner read")
                .is_none()
        );
    }
}
