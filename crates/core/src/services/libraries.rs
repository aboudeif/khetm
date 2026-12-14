//! Libraries & governance (Khetm Stage 2; master plan §4.3, §4.4,
//! §6; design contract in `docs/architecture/libraries.md`).
//!
//! A library is a community space that organizes and references
//! user-owned content. It never owns files: a reference points at a
//! node whose owner, identity and sharing mode are unchanged, and
//! removing the reference (or the whole library) never deletes the
//! original. Sections are one level only and own nothing.
//!
//! Two administrative roles exist and no more: the Owner (whole
//! library) and Responsibles, scoped to the whole library or to one
//! or more sections. Membership is a dynamic access group: the
//! permission engine evaluates it live, so joining grants and
//! leaving/removal revokes derived access on the next check.
//!
//! Defaults for unresolved decisions (documented, flagged in the
//! stage report): visibility `public` + membership `open` (#1;
//! approval/invitation policies are stored but joining under them is
//! rejected until decided), the owner appoints/removes responsibles
//! independently (#6), multiple responsibles per section (#7), one
//! file in multiple sections of a library (#11), and library
//! listings only ever show content the caller can already read (#2,
//! no metadata leakage for Selected content).

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, Capability, SharingMode};
use crate::types::Id;

use super::feed::{ActivityType, NewActivity};
use super::{Actor, RequestMeta};

/// Maximum library/section name length, in characters.
pub const LIBRARY_NAME_MAX_CHARS: usize = 100;
/// Maximum library/section description length, in characters.
pub const LIBRARY_DESCRIPTION_MAX_CHARS: usize = 2000;

/// One library, as returned by the API, with the caller's context.
#[derive(Debug, Clone, Serialize)]
pub struct Library {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub description: String,
    pub cover_blob_hash: Option<String>,
    /// `public` | `members`.
    pub visibility: String,
    /// `open` | `approval` | `invitation`.
    pub membership_policy: String,
    pub member_count: i64,
    pub section_count: i64,
    pub content_count: i64,
    /// Whether the caller is a member (the owner always is).
    pub is_member: bool,
    /// Whether the caller owns the library.
    pub is_owner: bool,
    /// Whether the caller is responsible for the whole library.
    pub is_responsible_whole: bool,
    /// Sections the caller is responsible for (empty when whole).
    pub responsible_section_ids: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One section of a library.
#[derive(Debug, Clone, Serialize)]
pub struct LibrarySection {
    pub id: String,
    pub library_id: String,
    pub name: String,
    pub description: String,
    pub position: i64,
    pub content_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One library member.
#[derive(Debug, Clone, Serialize)]
pub struct LibraryMember {
    pub user_id: String,
    pub display_name: String,
    pub joined_at: i64,
    pub is_owner: bool,
    pub is_responsible_whole: bool,
    pub responsible_section_ids: Vec<String>,
}

/// One responsible assignment (`section_id: None` = whole library).
#[derive(Debug, Clone, Serialize)]
pub struct Responsibility {
    pub id: String,
    pub library_id: String,
    pub user_id: String,
    pub section_id: Option<String>,
    pub created_by: String,
    pub created_at: i64,
}

/// One content reference, with the node's current metadata. Only
/// references whose node the caller can read are ever returned.
#[derive(Debug, Clone, Serialize)]
pub struct ContentReference {
    pub id: String,
    pub library_id: String,
    pub section_id: Option<String>,
    /// `file` | `folder`.
    pub node_kind: String,
    pub node_id: String,
    pub node_name: String,
    pub node_owner_id: String,
    pub sharing_mode: SharingMode,
    pub added_by: String,
    pub created_at: i64,
}

/// Create-library request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateLibraryRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// `public` (default) | `members`.
    pub visibility: Option<String>,
    /// `open` (default) | `approval` | `invitation`.
    pub membership_policy: Option<String>,
}

/// Update-library request body; absent fields stay unchanged.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateLibraryRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub visibility: Option<String>,
    pub membership_policy: Option<String>,
}

/// Create/update-section request body.
#[derive(Debug, Clone, Deserialize)]
pub struct SectionRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub position: Option<i64>,
}

/// Add-content request body.
#[derive(Debug, Clone, Deserialize)]
pub struct AddContentRequest {
    /// `file` | `folder`.
    pub node_kind: String,
    pub node_id: String,
    /// Target section; absent = the unsectioned area.
    pub section_id: Option<String>,
}

/// Assign-responsible request body.
#[derive(Debug, Clone, Deserialize)]
pub struct AssignResponsibleRequest {
    pub user_id: String,
    /// Absent = responsible for the whole library.
    pub section_id: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct LibraryRow {
    id: String,
    owner_id: String,
    name: String,
    description: String,
    cover_blob_hash: Option<String>,
    visibility: String,
    membership_policy: String,
    /// Moderation restriction (Stage 4): blocked libraries are
    /// visible to admins only and grant no derived access.
    is_blocked: i64,
    created_at: i64,
    updated_at: i64,
}

/// The caller's relationship to one library.
#[derive(Debug, Clone, Default)]
struct ViewerContext {
    is_member: bool,
    is_responsible_whole: bool,
    responsible_section_ids: Vec<String>,
}

impl ViewerContext {
    /// Owner, admin, or whole-library responsible: manages the
    /// library structure (sections) and any content scope.
    fn manages_whole(&self, actor: &Actor, library: &LibraryRow) -> bool {
        actor.is_admin || library.owner_id == actor.user_id || self.is_responsible_whole
    }

    /// Whether the caller may manage content in `section_id`'s scope
    /// (`None` = unsectioned area, whole-library managers only).
    fn manages_scope(&self, actor: &Actor, library: &LibraryRow, section_id: Option<&str>) -> bool {
        if self.manages_whole(actor, library) {
            return true;
        }
        match section_id {
            Some(section_id) => self
                .responsible_section_ids
                .iter()
                .any(|id| id == section_id),
            None => false,
        }
    }
}

fn validate_name(name: &str, detail: &'static str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > LIBRARY_NAME_MAX_CHARS {
        return Err(AppError::validation_failed(detail));
    }
    Ok(trimmed.to_string())
}

fn validate_description(description: &str) -> AppResult<String> {
    if description.chars().count() > LIBRARY_DESCRIPTION_MAX_CHARS {
        return Err(AppError::validation_failed("library.description_too_long"));
    }
    Ok(description.to_string())
}

fn validate_visibility(value: &str) -> AppResult<&str> {
    match value {
        "public" | "members" => Ok(value),
        _ => Err(AppError::validation_failed("library.invalid_visibility")),
    }
}

fn validate_membership_policy(value: &str) -> AppResult<&str> {
    match value {
        "open" | "approval" | "invitation" => Ok(value),
        _ => Err(AppError::validation_failed(
            "library.invalid_membership_policy",
        )),
    }
}

fn library_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    library: &LibraryRow,
    details: serde_json::Value,
) -> ActivityEvent {
    ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some("library".to_string()),
        target_id: Some(library.id.clone()),
        file_id: None,
        outcome: Outcome::Success,
        file_name_snapshot: Some(library.name.clone()),
        file_path_snapshot: None,
        version_id: None,
        details,
        correlation_id: meta.correlation_id.clone(),
    }
}

async fn load_library(db: &Db, library_id: &str) -> AppResult<Option<LibraryRow>> {
    let row: Option<LibraryRow> = sqlx::query_as(
        "SELECT id, owner_id, name, description, cover_blob_hash, visibility, \
         membership_policy, is_blocked, created_at, updated_at \
         FROM libraries WHERE id = ?",
    )
    .bind(library_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row)
}

async fn viewer_context(db: &Db, actor: &Actor, library_id: &str) -> AppResult<ViewerContext> {
    let is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM library_members WHERE library_id = ? AND user_id = ?)",
    )
    .bind(library_id)
    .bind(&actor.user_id)
    .fetch_one(db.pool())
    .await?;
    let sections: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT section_id FROM library_responsibilities \
         WHERE library_id = ? AND user_id = ?",
    )
    .bind(library_id)
    .bind(&actor.user_id)
    .fetch_all(db.pool())
    .await?;
    let mut ctx = ViewerContext {
        is_member,
        ..ViewerContext::default()
    };
    for section_id in sections {
        match section_id {
            None => ctx.is_responsible_whole = true,
            Some(id) => ctx.responsible_section_ids.push(id),
        }
    }
    Ok(ctx)
}

/// Whether the caller may see this library at all. Public libraries
/// are visible to every authenticated caller; members-only libraries
/// to members, the owner and admins. Invisible libraries answer
/// `NotFound` (no existence oracle).
fn can_view(actor: &Actor, library: &LibraryRow, ctx: &ViewerContext) -> bool {
    // Moderation-blocked libraries are admin-only, owner included
    // (mirrors blocked content in the permission engine).
    if library.is_blocked != 0 {
        return actor.is_admin;
    }
    library.visibility == "public"
        || ctx.is_member
        || library.owner_id == actor.user_id
        || actor.is_admin
}

async fn require_viewable(
    db: &Db,
    actor: &Actor,
    library_id: &str,
) -> AppResult<(LibraryRow, ViewerContext)> {
    let library = load_library(db, library_id)
        .await?
        .ok_or(AppError::NotFound)?;
    let ctx = viewer_context(db, actor, library_id).await?;
    if !can_view(actor, &library, &ctx) {
        return Err(AppError::NotFound);
    }
    Ok((library, ctx))
}

fn require_owner_or_admin(actor: &Actor, library: &LibraryRow) -> AppResult<()> {
    if actor.is_admin || library.owner_id == actor.user_id {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

async fn to_library_dto(
    db: &Db,
    actor: &Actor,
    library: LibraryRow,
    ctx: ViewerContext,
) -> AppResult<Library> {
    let member_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_members WHERE library_id = ?")
            .bind(&library.id)
            .fetch_one(db.pool())
            .await?;
    let section_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_sections WHERE library_id = ?")
            .bind(&library.id)
            .fetch_one(db.pool())
            .await?;
    let content_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_content_references WHERE library_id = ?")
            .bind(&library.id)
            .fetch_one(db.pool())
            .await?;
    Ok(Library {
        is_owner: library.owner_id == actor.user_id,
        id: library.id,
        owner_id: library.owner_id,
        name: library.name,
        description: library.description,
        cover_blob_hash: library.cover_blob_hash,
        visibility: library.visibility,
        membership_policy: library.membership_policy,
        member_count,
        section_count,
        content_count,
        is_member: ctx.is_member,
        is_responsible_whole: ctx.is_responsible_whole,
        responsible_section_ids: ctx.responsible_section_ids,
        created_at: library.created_at,
        updated_at: library.updated_at,
    })
}

/// Create a library owned by the caller, who becomes its first
/// member in the same transaction.
pub async fn create_library(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreateLibraryRequest,
) -> AppResult<Library> {
    let name = validate_name(&req.name, "library.invalid_name")?;
    let description = validate_description(&req.description)?;
    let visibility = validate_visibility(req.visibility.as_deref().unwrap_or("public"))?;
    let membership_policy =
        validate_membership_policy(req.membership_policy.as_deref().unwrap_or("open"))?;
    let now = now_epoch_ms();
    let row = LibraryRow {
        id: Id::new().to_string(),
        owner_id: actor.user_id.clone(),
        name,
        description,
        cover_blob_hash: None,
        visibility: visibility.to_string(),
        membership_policy: membership_policy.to_string(),
        is_blocked: 0,
        created_at: now,
        updated_at: now,
    };
    let event = library_event(
        actor,
        meta,
        "library.created",
        &row,
        json!({ "visibility": row.visibility, "membership_policy": row.membership_policy }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO libraries (id, owner_id, name, description, cover_blob_hash, \
         visibility, membership_policy, created_at, updated_at) \
         VALUES (?, ?, ?, ?, NULL, ?, ?, ?, ?)",
    )
    .bind(&row.id)
    .bind(&row.owner_id)
    .bind(&row.name)
    .bind(&row.description)
    .bind(&row.visibility)
    .bind(&row.membership_policy)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO library_members (library_id, user_id, joined_at) VALUES (?, ?, ?)")
        .bind(&row.id)
        .bind(&actor.user_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    super::feed::record(
        &mut tx,
        &NewActivity::new(&actor.user_id, ActivityType::LibraryCreated)
            .target("library", &row.id)
            .library(&row.id),
    )
    .await?;
    tx.commit().await?;
    let ctx = ViewerContext {
        is_member: true,
        ..ViewerContext::default()
    };
    to_library_dto(db, actor, row, ctx).await
}

/// List libraries visible to the caller: public ones plus their own
/// memberships. `mine_only` restricts to memberships; `query`
/// filters by name/description substring.
pub async fn list_libraries(
    db: &Db,
    actor: &Actor,
    query: Option<&str>,
    mine_only: bool,
    limit: i64,
) -> AppResult<Vec<Library>> {
    let pattern = format!("%{}%", query.unwrap_or("").trim());
    let rows: Vec<LibraryRow> = sqlx::query_as(
        "SELECT l.id, l.owner_id, l.name, l.description, l.cover_blob_hash, \
         l.visibility, l.membership_policy, l.is_blocked, l.created_at, l.updated_at \
         FROM libraries l \
         WHERE (l.is_blocked = 0 OR ? = 1) \
           AND (l.visibility = 'public' \
                OR EXISTS(SELECT 1 FROM library_members m \
                          WHERE m.library_id = l.id AND m.user_id = ?) \
                OR ? = 1) \
           AND (? = 0 OR EXISTS(SELECT 1 FROM library_members m2 \
                                WHERE m2.library_id = l.id AND m2.user_id = ?)) \
           AND (l.name LIKE ? OR l.description LIKE ?) \
         ORDER BY l.created_at DESC, l.id DESC LIMIT ?",
    )
    .bind(i64::from(actor.is_admin))
    .bind(&actor.user_id)
    .bind(i64::from(actor.is_admin))
    .bind(i64::from(mine_only))
    .bind(&actor.user_id)
    .bind(&pattern)
    .bind(&pattern)
    .bind(limit.clamp(1, 200))
    .fetch_all(db.pool())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let ctx = viewer_context(db, actor, &row.id).await?;
        out.push(to_library_dto(db, actor, row, ctx).await?);
    }
    Ok(out)
}

/// Fetch one library the caller may see.
pub async fn get_library(db: &Db, actor: &Actor, library_id: &str) -> AppResult<Library> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    to_library_dto(db, actor, library, ctx).await
}

/// Update library settings. Owner or admin only.
pub async fn update_library(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &UpdateLibraryRequest,
) -> AppResult<Library> {
    let (mut library, ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    if let Some(name) = &req.name {
        library.name = validate_name(name, "library.invalid_name")?;
    }
    if let Some(description) = &req.description {
        library.description = validate_description(description)?;
    }
    if let Some(visibility) = &req.visibility {
        library.visibility = validate_visibility(visibility)?.to_string();
    }
    if let Some(policy) = &req.membership_policy {
        library.membership_policy = validate_membership_policy(policy)?.to_string();
    }
    library.updated_at = now_epoch_ms();
    let event = library_event(actor, meta, "library.updated", &library, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE libraries SET name = ?, description = ?, visibility = ?, \
         membership_policy = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&library.name)
    .bind(&library.description)
    .bind(&library.visibility)
    .bind(&library.membership_policy)
    .bind(library.updated_at)
    .bind(&library.id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    to_library_dto(db, actor, library, ctx).await
}

/// Delete a library. Owner or admin only. References, sections,
/// memberships and responsibilities cascade away; referenced
/// originals are never touched.
pub async fn delete_library(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
) -> AppResult<()> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    let event = library_event(actor, meta, "library.deleted", &library, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM libraries WHERE id = ?")
        .bind(&library.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// Join a library. Only the `open` policy admits self-service joins
/// today (unresolved decision #1); approval/invitation libraries
/// reject until their workflow is decided. Idempotent.
pub async fn join_library(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
) -> AppResult<Library> {
    let library = load_library(db, library_id)
        .await?
        .ok_or(AppError::NotFound)?;
    let ctx = viewer_context(db, actor, library_id).await?;
    if ctx.is_member {
        return to_library_dto(db, actor, library, ctx).await;
    }
    if library.membership_policy != "open" {
        return Err(AppError::validation_failed("library.membership_closed"));
    }
    let event = library_event(actor, meta, "library.member_joined", &library, json!({}));
    let mut tx = db.pool().begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO library_members (library_id, user_id, joined_at) \
         VALUES (?, ?, ?)",
    )
    .bind(&library.id)
    .bind(&actor.user_id)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    audit_record(&mut tx, &event).await?;
    if inserted != 0 {
        super::feed::record(
            &mut tx,
            &NewActivity::new(&actor.user_id, ActivityType::LibraryJoined)
                .target("library", &library.id)
                .library(&library.id),
        )
        .await?;
    }
    tx.commit().await?;
    let ctx = viewer_context(db, actor, library_id).await?;
    to_library_dto(db, actor, library, ctx).await
}

/// Leave a library. The owner cannot leave (delete or transfer —
/// transfer is not built yet). Leaving revokes derived access and
/// drops the caller's responsibilities in the same transaction.
pub async fn leave_library(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
) -> AppResult<()> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if library.owner_id == actor.user_id {
        return Err(AppError::validation_failed("library.owner_cannot_leave"));
    }
    if !ctx.is_member {
        return Ok(());
    }
    let event = library_event(actor, meta, "library.member_left", &library, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM library_members WHERE library_id = ? AND user_id = ?")
        .bind(&library.id)
        .bind(&actor.user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM library_responsibilities WHERE library_id = ? AND user_id = ?")
        .bind(&library.id)
        .bind(&actor.user_id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// List members of a viewable library.
pub async fn list_members(
    db: &Db,
    actor: &Actor,
    library_id: &str,
) -> AppResult<Vec<LibraryMember>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT m.user_id, u.display_name, m.joined_at \
         FROM library_members m JOIN users u ON u.id = m.user_id \
         WHERE m.library_id = ? ORDER BY m.joined_at ASC, m.user_id ASC",
    )
    .bind(&library.id)
    .fetch_all(db.pool())
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (user_id, display_name, joined_at) in rows {
        let member_actor = Actor::new(&user_id, false);
        let ctx = viewer_context(db, &member_actor, &library.id).await?;
        out.push(LibraryMember {
            is_owner: library.owner_id == user_id,
            user_id,
            display_name,
            joined_at,
            is_responsible_whole: ctx.is_responsible_whole,
            responsible_section_ids: ctx.responsible_section_ids,
        });
    }
    Ok(out)
}

/// Remove a member. Owner or admin only; the owner cannot be
/// removed. Derived access ends immediately.
pub async fn remove_member(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    user_id: &str,
) -> AppResult<()> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    if library.owner_id == user_id {
        return Err(AppError::validation_failed(
            "library.owner_cannot_be_removed",
        ));
    }
    let event = library_event(
        actor,
        meta,
        "library.member_removed",
        &library,
        json!({ "user_id": user_id }),
    );
    let mut tx = db.pool().begin().await?;
    let removed = sqlx::query("DELETE FROM library_members WHERE library_id = ? AND user_id = ?")
        .bind(&library.id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if removed == 0 {
        return Err(AppError::NotFound);
    }
    sqlx::query("DELETE FROM library_responsibilities WHERE library_id = ? AND user_id = ?")
        .bind(&library.id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// List sections of a viewable library, in display order.
pub async fn list_sections(
    db: &Db,
    actor: &Actor,
    library_id: &str,
) -> AppResult<Vec<LibrarySection>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let rows: Vec<(String, String, String, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT s.id, s.name, s.description, s.position, s.created_at, s.updated_at, \
         (SELECT COUNT(*) FROM library_content_references r WHERE r.section_id = s.id) \
         FROM library_sections s WHERE s.library_id = ? \
         ORDER BY s.position ASC, s.created_at ASC, s.id ASC",
    )
    .bind(&library.id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, name, description, position, created_at, updated_at, content_count)| {
                LibrarySection {
                    id,
                    library_id: library.id.clone(),
                    name,
                    description,
                    position,
                    content_count,
                    created_at,
                    updated_at,
                }
            },
        )
        .collect())
}

/// Create a section. Owner, admin, or whole-library responsible.
pub async fn create_section(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &SectionRequest,
) -> AppResult<LibrarySection> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let name = validate_name(&req.name, "library.invalid_section_name")?;
    let description = validate_description(&req.description)?;
    let now = now_epoch_ms();
    let section = LibrarySection {
        id: Id::new().to_string(),
        library_id: library.id.clone(),
        name,
        description,
        position: req.position.unwrap_or(0),
        content_count: 0,
        created_at: now,
        updated_at: now,
    };
    let event = library_event(
        actor,
        meta,
        "library.section_created",
        &library,
        json!({ "section_id": section.id, "name": section.name }),
    );
    let mut tx = db.pool().begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO library_sections \
         (id, library_id, name, description, position, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&section.id)
    .bind(&section.library_id)
    .bind(&section.name)
    .bind(&section.description)
    .bind(section.position)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(AppError::Conflict);
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(section)
}

/// Update a section. Owner/admin/whole-library responsible, or the
/// responsible for that section.
pub async fn update_section(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    section_id: &str,
    req: &SectionRequest,
) -> AppResult<LibrarySection> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_scope(actor, &library, Some(section_id)) {
        return Err(AppError::Forbidden);
    }
    let name = validate_name(&req.name, "library.invalid_section_name")?;
    let description = validate_description(&req.description)?;
    let existing: Option<(i64, i64)> = sqlx::query_as(
        "SELECT position, created_at FROM library_sections \
         WHERE id = ? AND library_id = ?",
    )
    .bind(section_id)
    .bind(&library.id)
    .fetch_optional(db.pool())
    .await?;
    let (old_position, created_at) = existing.ok_or(AppError::NotFound)?;
    let position = req.position.unwrap_or(old_position);
    let now = now_epoch_ms();
    let event = library_event(
        actor,
        meta,
        "library.section_updated",
        &library,
        json!({ "section_id": section_id, "name": name }),
    );
    let mut tx = db.pool().begin().await?;
    let updated = sqlx::query(
        "UPDATE OR IGNORE library_sections SET name = ?, description = ?, \
         position = ?, updated_at = ? WHERE id = ? AND library_id = ?",
    )
    .bind(&name)
    .bind(&description)
    .bind(position)
    .bind(now)
    .bind(section_id)
    .bind(&library.id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(AppError::Conflict);
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    let content_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_content_references WHERE section_id = ?")
            .bind(section_id)
            .fetch_one(db.pool())
            .await?;
    Ok(LibrarySection {
        id: section_id.to_string(),
        library_id: library.id,
        name,
        description,
        position,
        content_count,
        created_at,
        updated_at: now,
    })
}

/// Delete a section. Owner, admin, or whole-library responsible.
/// Its references become unsectioned; nothing is deleted from the
/// library or from owners' drives.
pub async fn delete_section(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    section_id: &str,
) -> AppResult<()> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let event = library_event(
        actor,
        meta,
        "library.section_deleted",
        &library,
        json!({ "section_id": section_id }),
    );
    let mut tx = db.pool().begin().await?;
    let deleted = sqlx::query("DELETE FROM library_sections WHERE id = ? AND library_id = ?")
        .bind(section_id)
        .bind(&library.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    if deleted == 0 {
        return Err(AppError::NotFound);
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// List responsible assignments of a viewable library.
pub async fn list_responsibilities(
    db: &Db,
    actor: &Actor,
    library_id: &str,
) -> AppResult<Vec<Responsibility>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let rows: Vec<(String, String, Option<String>, String, i64)> = sqlx::query_as(
        "SELECT id, user_id, section_id, created_by, created_at \
         FROM library_responsibilities WHERE library_id = ? \
         ORDER BY created_at ASC, id ASC",
    )
    .bind(&library.id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, user_id, section_id, created_by, created_at)| Responsibility {
                id,
                library_id: library.id.clone(),
                user_id,
                section_id,
                created_by,
                created_at,
            },
        )
        .collect())
}

/// Assign a responsible. Owner or admin only (unresolved decision
/// #6; current default: the owner appoints independently). The
/// assignee becomes a member if they are not one yet, so scope
/// checks and derived access stay uniform.
pub async fn assign_responsible(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &AssignResponsibleRequest,
) -> AppResult<Responsibility> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    if library.owner_id == req.user_id {
        return Err(AppError::validation_failed("library.owner_is_responsible"));
    }
    let user_exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
        .bind(&req.user_id)
        .fetch_one(db.pool())
        .await?;
    if !user_exists {
        return Err(AppError::validation_failed("library.unknown_user"));
    }
    if let Some(section_id) = &req.section_id {
        let section_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM library_sections WHERE id = ? AND library_id = ?)",
        )
        .bind(section_id)
        .bind(&library.id)
        .fetch_one(db.pool())
        .await?;
        if !section_exists {
            return Err(AppError::NotFound);
        }
    }
    let now = now_epoch_ms();
    let responsibility = Responsibility {
        id: Id::new().to_string(),
        library_id: library.id.clone(),
        user_id: req.user_id.clone(),
        section_id: req.section_id.clone(),
        created_by: actor.user_id.clone(),
        created_at: now,
    };
    let event = library_event(
        actor,
        meta,
        "library.responsible_assigned",
        &library,
        json!({ "user_id": req.user_id, "section_id": req.section_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT OR IGNORE INTO library_members (library_id, user_id, joined_at) \
         VALUES (?, ?, ?)",
    )
    .bind(&library.id)
    .bind(&req.user_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO library_responsibilities \
         (id, library_id, user_id, section_id, created_by, created_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&responsibility.id)
    .bind(&library.id)
    .bind(&req.user_id)
    .bind(&req.section_id)
    .bind(&actor.user_id)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        // Already assigned in this scope: return the existing row.
        let existing: Option<(String, String, i64)> = sqlx::query_as(
            "SELECT id, created_by, created_at FROM library_responsibilities \
             WHERE library_id = ? AND user_id = ? AND section_id IS ?",
        )
        .bind(&library.id)
        .bind(&req.user_id)
        .bind(&req.section_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let (id, created_by, created_at) = existing.ok_or(AppError::Conflict)?;
        return Ok(Responsibility {
            id,
            created_by,
            created_at,
            ..responsibility
        });
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(responsibility)
}

/// Remove a responsible assignment. Owner or admin only. Membership
/// is kept; only the responsibility ends.
pub async fn remove_responsible(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    responsibility_id: &str,
) -> AppResult<()> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    let event = library_event(
        actor,
        meta,
        "library.responsible_removed",
        &library,
        json!({ "responsibility_id": responsibility_id }),
    );
    let mut tx = db.pool().begin().await?;
    let deleted =
        sqlx::query("DELETE FROM library_responsibilities WHERE id = ? AND library_id = ?")
            .bind(responsibility_id)
            .bind(&library.id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    if deleted == 0 {
        return Err(AppError::NotFound);
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

struct NodeInfo {
    owner_id: String,
    name: String,
    mode: SharingMode,
    is_blocked: bool,
    is_deleted: bool,
}

async fn load_node(db: &Db, node_kind: &str, node_id: &str) -> AppResult<Option<NodeInfo>> {
    let row: Option<(String, String, String, i64, i64)> = match node_kind {
        "file" => {
            sqlx::query_as(
                "SELECT owner_id, name, sharing_mode, is_blocked, is_deleted \
                 FROM files WHERE id = ?",
            )
            .bind(node_id)
            .fetch_optional(db.pool())
            .await?
        }
        "folder" => {
            sqlx::query_as(
                "SELECT owner_id, name, sharing_mode, is_blocked, is_deleted \
                 FROM folders WHERE id = ?",
            )
            .bind(node_id)
            .fetch_optional(db.pool())
            .await?
        }
        _ => return Err(AppError::validation_failed("share.invalid_node_kind")),
    };
    match row {
        Some((owner_id, name, mode, is_blocked, is_deleted)) => Ok(Some(NodeInfo {
            owner_id,
            name,
            mode: SharingMode::from_db_value(&mode)?,
            is_blocked: is_blocked != 0,
            is_deleted: is_deleted != 0,
        })),
        None => Ok(None),
    }
}

/// Add a content reference to a library (master plan §6).
///
/// Rules: the caller must be a member; a Private, blocked or trashed
/// node can never be referenced; a Selected node may only be added
/// by its owner (or an admin), because referencing it grants every
/// member read access; a Public node may be added by its owner or
/// by a manager of the target scope. The original is never copied
/// or re-owned.
pub async fn add_content(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &AddContentRequest,
) -> AppResult<ContentReference> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.is_member && !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    if let Some(section_id) = &req.section_id {
        let section_exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM library_sections WHERE id = ? AND library_id = ?)",
        )
        .bind(section_id)
        .bind(&library.id)
        .fetch_one(db.pool())
        .await?;
        if !section_exists {
            return Err(AppError::NotFound);
        }
    }
    let node = load_node(db, &req.node_kind, &req.node_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if node.is_deleted || node.is_blocked {
        return Err(AppError::NotFound);
    }
    if node.mode == SharingMode::Private {
        return Err(AppError::validation_failed("library.private_content"));
    }
    let is_node_owner = node.owner_id == actor.user_id;
    let allowed = actor.is_admin
        || is_node_owner
        || (node.mode == SharingMode::Public
            && ctx.manages_scope(actor, &library, req.section_id.as_deref()));
    if !allowed {
        return Err(AppError::Forbidden);
    }
    let now = now_epoch_ms();
    let reference = ContentReference {
        id: Id::new().to_string(),
        library_id: library.id.clone(),
        section_id: req.section_id.clone(),
        node_kind: req.node_kind.clone(),
        node_id: req.node_id.clone(),
        node_name: node.name.clone(),
        node_owner_id: node.owner_id.clone(),
        sharing_mode: node.mode,
        added_by: actor.user_id.clone(),
        created_at: now,
    };
    let mut event = library_event(
        actor,
        meta,
        "library.content_added",
        &library,
        json!({
            "node_kind": req.node_kind,
            "node_id": req.node_id,
            "section_id": req.section_id,
        }),
    );
    if req.node_kind == "file" {
        event.file_id = Some(req.node_id.clone());
    }
    let mut tx = db.pool().begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO library_content_references \
         (id, library_id, section_id, node_kind, node_id, added_by, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&reference.id)
    .bind(&library.id)
    .bind(&req.section_id)
    .bind(&req.node_kind)
    .bind(&req.node_id)
    .bind(&actor.user_id)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(AppError::Conflict);
    }
    audit_record(&mut tx, &event).await?;
    super::feed::record(
        &mut tx,
        &NewActivity::new(&actor.user_id, ActivityType::LibraryContentAdded)
            .target(&req.node_kind, &req.node_id)
            .library(&library.id)
            .node(&req.node_kind, &req.node_id)
            .details(json!({ "section_id": req.section_id })),
    )
    .await?;
    tx.commit().await?;
    Ok(reference)
}

/// Remove a content reference. The node owner, the library owner, a
/// responsible for the reference's scope, or an admin may remove it.
/// The original is untouched; access derived from this library ends
/// immediately, other grants stay valid.
pub async fn remove_content(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    reference_id: &str,
) -> AppResult<()> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    let row: Option<(Option<String>, String, String)> = sqlx::query_as(
        "SELECT section_id, node_kind, node_id FROM library_content_references \
         WHERE id = ? AND library_id = ?",
    )
    .bind(reference_id)
    .bind(&library.id)
    .fetch_optional(db.pool())
    .await?;
    let (section_id, node_kind, node_id) = row.ok_or(AppError::NotFound)?;
    let node_owner = load_node(db, &node_kind, &node_id)
        .await?
        .map(|node| node.owner_id);
    let allowed = actor.is_admin
        || node_owner.as_deref() == Some(actor.user_id.as_str())
        || ctx.manages_scope(actor, &library, section_id.as_deref());
    if !allowed {
        return Err(AppError::Forbidden);
    }
    let mut event = library_event(
        actor,
        meta,
        "library.content_removed",
        &library,
        json!({ "node_kind": node_kind, "node_id": node_id, "section_id": section_id }),
    );
    if node_kind == "file" {
        event.file_id = Some(node_id.clone());
    }
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM library_content_references WHERE id = ? AND library_id = ?")
        .bind(reference_id)
        .bind(&library.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// List a library's content references the caller can read.
/// References to nodes the caller cannot read (Selected content for
/// non-members, blocked/trashed nodes) are omitted entirely — no
/// metadata leakage (unresolved decision #2, safe default).
/// `section_id`: `None` = all, `Some(None)` = unsectioned only,
/// `Some(Some(id))` = one section.
pub async fn list_content(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    section_id: Option<Option<&str>>,
    limit: i64,
) -> AppResult<Vec<ContentReference>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let rows: Vec<(String, Option<String>, String, String, String, i64)> = sqlx::query_as(
        "SELECT id, section_id, node_kind, node_id, added_by, created_at \
             FROM library_content_references WHERE library_id = ? \
             ORDER BY created_at DESC, id DESC LIMIT ?",
    )
    .bind(&library.id)
    .bind(limit.clamp(1, 500))
    .fetch_all(db.pool())
    .await?;
    let mut out = Vec::new();
    for (id, ref_section_id, node_kind, node_id, added_by, created_at) in rows {
        match section_id {
            Some(None) if ref_section_id.is_some() => continue,
            Some(Some(wanted)) if ref_section_id.as_deref() != Some(wanted) => continue,
            _ => {}
        }
        let Some(node) = load_node(db, &node_kind, &node_id).await? else {
            continue;
        };
        if node.is_deleted || node.is_blocked {
            continue;
        }
        if !permissions::can(db, Some(actor), &node_kind, &node_id, Capability::Read).await? {
            continue;
        }
        out.push(ContentReference {
            id,
            library_id: library.id.clone(),
            section_id: ref_section_id,
            node_kind,
            node_id,
            node_name: node.name,
            node_owner_id: node.owner_id,
            sharing_mode: node.mode,
            added_by,
            created_at,
        });
    }
    Ok(out)
}

/// Whether a node is referenced by any library. The permission
/// engine uses this to refuse making referenced content Private
/// (master plan §6: remove it from all libraries first).
pub async fn node_is_referenced(db: &Db, node_kind: &str, node_id: &str) -> AppResult<bool> {
    let referenced: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM library_content_references \
         WHERE node_kind = ? AND node_id = ?)",
    )
    .bind(node_kind)
    .bind(node_id)
    .fetch_one(db.pool())
    .await?;
    Ok(referenced)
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
             VALUES (?, ?, ?, 'notes.txt', 'other', 0, ?, 0, 0)",
        )
        .bind(file_id)
        .bind(&root)
        .bind(owner)
        .bind(mode)
        .execute(db.pool())
        .await
        .expect("seed file");
    }

    fn create_req(name: &str) -> CreateLibraryRequest {
        CreateLibraryRequest {
            name: name.to_string(),
            description: String::new(),
            visibility: None,
            membership_policy: None,
        }
    }

    #[tokio::test]
    async fn library_lifecycle_and_membership_access() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "member-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-1", "selected").await;
        let owner = Actor::new("owner-1", false);
        let member = Actor::new("member-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let library = create_library(&db, &owner, &meta, &create_req("History"))
            .await
            .expect("create library");
        assert!(library.is_owner && library.is_member);
        assert_eq!(library.member_count, 1);

        // Selected file referenced by the library: members read,
        // outsiders do not, and the listing hides it from outsiders.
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
        assert!(
            !permissions::can(&db, Some(&member), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("join");
        assert!(
            permissions::can(&db, Some(&member), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        // Library membership grants read, not download.
        assert!(
            !permissions::can(&db, Some(&member), "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        assert!(
            !permissions::can(&db, Some(&outsider), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        let outsider_view = list_content(&db, &outsider, &library.id, None, 50)
            .await
            .expect("list content");
        assert!(outsider_view.is_empty());
        let member_view = list_content(&db, &member, &library.id, None, 50)
            .await
            .expect("list content");
        assert_eq!(member_view.len(), 1);

        // Leaving revokes derived access immediately.
        leave_library(&db, &member, &meta, &library.id)
            .await
            .expect("leave");
        assert!(
            !permissions::can(&db, Some(&member), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );

        // Owner cannot leave; removal by owner revokes too.
        assert!(
            leave_library(&db, &owner, &meta, &library.id)
                .await
                .is_err()
        );
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("rejoin");
        remove_member(&db, &owner, &meta, &library.id, "member-1")
            .await
            .expect("remove member");
        assert!(
            !permissions::can(&db, Some(&member), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
    }

    #[tokio::test]
    async fn private_content_cannot_be_referenced_and_referenced_cannot_go_private() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_file(&db, "owner-1", "file-1", "private").await;
        let owner = Actor::new("owner-1", false);
        let meta = RequestMeta::default();
        let library = create_library(&db, &owner, &meta, &create_req("Docs"))
            .await
            .expect("create");
        let add = AddContentRequest {
            node_kind: "file".to_string(),
            node_id: "file-1".to_string(),
            section_id: None,
        };
        assert!(
            add_content(&db, &owner, &meta, &library.id, &add)
                .await
                .is_err()
        );
        permissions::set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Selected)
            .await
            .expect("selected");
        let reference = add_content(&db, &owner, &meta, &library.id, &add)
            .await
            .expect("add selected");
        // Referenced content cannot go Private until unreferenced.
        assert!(
            permissions::set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Private)
                .await
                .is_err()
        );
        remove_content(&db, &owner, &meta, &library.id, &reference.id)
            .await
            .expect("remove reference");
        permissions::set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Private)
            .await
            .expect("private after removal");
        // The original survives reference removal.
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM files WHERE id = 'file-1')")
                .fetch_one(db.pool())
                .await
                .expect("exists");
        assert!(exists);
    }

    #[tokio::test]
    async fn responsible_scope_is_enforced() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "resp-1").await;
        seed_user(&db, "author-1").await;
        seed_file(&db, "author-1", "file-1", "public").await;
        let owner = Actor::new("owner-1", false);
        let resp = Actor::new("resp-1", false);
        let meta = RequestMeta::default();
        let library = create_library(&db, &owner, &meta, &create_req("Science"))
            .await
            .expect("create");
        let section_a = create_section(
            &db,
            &owner,
            &meta,
            &library.id,
            &SectionRequest {
                name: "Physics".to_string(),
                description: String::new(),
                position: None,
            },
        )
        .await
        .expect("section a");
        let section_b = create_section(
            &db,
            &owner,
            &meta,
            &library.id,
            &SectionRequest {
                name: "Chemistry".to_string(),
                description: String::new(),
                position: None,
            },
        )
        .await
        .expect("section b");
        // Duplicate section name conflicts.
        assert!(
            create_section(
                &db,
                &owner,
                &meta,
                &library.id,
                &SectionRequest {
                    name: "Physics".to_string(),
                    description: String::new(),
                    position: None,
                },
            )
            .await
            .is_err()
        );
        assign_responsible(
            &db,
            &owner,
            &meta,
            &library.id,
            &AssignResponsibleRequest {
                user_id: "resp-1".to_string(),
                section_id: Some(section_a.id.clone()),
            },
        )
        .await
        .expect("assign responsible");
        // Section responsible manages public content in their section…
        let reference = add_content(
            &db,
            &resp,
            &meta,
            &library.id,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-1".to_string(),
                section_id: Some(section_a.id.clone()),
            },
        )
        .await
        .expect("add in own section");
        // …but not in another section, and cannot create sections.
        assert!(
            add_content(
                &db,
                &resp,
                &meta,
                &library.id,
                &AddContentRequest {
                    node_kind: "file".to_string(),
                    node_id: "file-1".to_string(),
                    section_id: Some(section_b.id.clone()),
                },
            )
            .await
            .is_err()
        );
        assert!(
            create_section(
                &db,
                &resp,
                &meta,
                &library.id,
                &SectionRequest {
                    name: "Biology".to_string(),
                    description: String::new(),
                    position: None,
                },
            )
            .await
            .is_err()
        );
        // Removing the reference in their scope works; deleting the
        // section unsections remaining references instead of losing
        // them.
        remove_content(&db, &resp, &meta, &library.id, &reference.id)
            .await
            .expect("remove in own section");
        let author = Actor::new("author-1", false);
        join_library(&db, &author, &meta, &library.id)
            .await
            .expect("author joins");
        add_content(
            &db,
            &author,
            &meta,
            &library.id,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-1".to_string(),
                section_id: Some(section_b.id.clone()),
            },
        )
        .await
        .expect("author adds own public file");
        delete_section(&db, &owner, &meta, &library.id, &section_b.id)
            .await
            .expect("delete section");
        let unsectioned = list_content(&db, &owner, &library.id, Some(None), 50)
            .await
            .expect("list unsectioned");
        assert_eq!(unsectioned.len(), 1);
    }

    #[tokio::test]
    async fn members_only_library_is_invisible_to_outsiders() {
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
                name: "Private Club".to_string(),
                description: String::new(),
                visibility: Some("members".to_string()),
                membership_policy: Some("invitation".to_string()),
            },
        )
        .await
        .expect("create");
        assert!(get_library(&db, &outsider, &library.id).await.is_err());
        let listed = list_libraries(&db, &outsider, None, false, 50)
            .await
            .expect("list");
        assert!(listed.iter().all(|l| l.id != library.id));
        // Invitation policy rejects self-service joins for now.
        assert!(
            join_library(&db, &outsider, &meta, &library.id)
                .await
                .is_err()
        );
    }
}
