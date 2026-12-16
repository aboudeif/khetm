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
//! Membership policies (#1 mechanism, gap closure): `open` admits
//! self-service joins; `approval` collects join requests the owner
//! or a whole-library responsible decides; `invitation` admits via
//! manager-issued invitations the invitee accepts. Joining always
//! respects visibility — an invisible (members-only or blocked)
//! library answers `NotFound` to non-members, invitations excepted
//! (an invitation itself reveals the library's basic identity to the
//! invitee). Ownership transfer and cover upload follow the avatar
//! blob pattern.
//!
//! Defaults for unresolved decisions (documented, flagged in the
//! stage report): visibility `public` + membership `open` (#1), the
//! owner appoints/removes responsibles
//! independently (#6), multiple responsibles per section (#7), one
//! file in multiple sections of a library (#11), and library
//! listings only ever show content the caller can already read (#2,
//! no metadata leakage for Selected content).

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::hash::{hash_bytes, sha256_hex};
use crate::permissions::{self, Capability, SharingMode};
use crate::storage::BlobStore;
use crate::types::{Cursor, Id, Page, PatchField, SortedCursor};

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
    pub owner_name: String,
    pub owner_avatar_url: Option<String>,
    pub name: String,
    pub description: String,
    pub cover_blob_hash: Option<String>,
    /// Cover endpoint (`/api/v1/libraries/{id}/cover`) when a cover
    /// is set, else `None`.
    pub cover_url: Option<String>,
    /// `public` | `members`.
    pub visibility: String,
    /// `open` | `approval` | `invitation`.
    pub membership_policy: String,
    pub member_count: i64,
    pub follower_count: i64,
    pub is_following: bool,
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
    /// Caller's latest join-request status (`pending` | `approved` |
    /// `rejected` | `cancelled`), when one exists.
    pub join_request_status: Option<String>,
    /// Whether the caller holds a pending invitation.
    pub has_pending_invitation: bool,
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
    pub avatar_url: Option<String>,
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

/// Update-library request body. Tri-state (B-12): absent =
/// unchanged, explicit null clears description (name, visibility
/// and policy cannot be cleared), value = set.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateLibraryRequest {
    #[serde(default)]
    pub name: PatchField<String>,
    #[serde(default)]
    pub description: PatchField<String>,
    #[serde(default)]
    pub visibility: PatchField<String>,
    #[serde(default)]
    pub membership_policy: PatchField<String>,
}

/// Update-section request body (tri-state like library update).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct UpdateSectionRequest {
    #[serde(default)]
    pub name: PatchField<String>,
    #[serde(default)]
    pub description: PatchField<String>,
    #[serde(default)]
    pub position: PatchField<i64>,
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

/// Invite-member request body.
#[derive(Debug, Clone, Deserialize)]
pub struct InviteMemberRequest {
    pub user_id: String,
}

/// Transfer-ownership request body.
#[derive(Debug, Clone, Deserialize)]
pub struct TransferOwnershipRequest {
    pub user_id: String,
}

/// Request-to-join body (optional message to the deciders).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct JoinRequestBody {
    #[serde(default)]
    pub message: String,
}

/// One join request (approval workflow).
#[derive(Debug, Clone, Serialize)]
pub struct LibraryJoinRequest {
    pub id: String,
    pub library_id: String,
    pub library_name: String,
    pub user_id: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub message: String,
    /// `pending` | `approved` | `rejected` | `cancelled`.
    pub status: String,
    pub created_at: i64,
    pub decided_by: Option<String>,
    pub decided_at: Option<i64>,
}

/// One membership invitation.
#[derive(Debug, Clone, Serialize)]
pub struct LibraryInvitation {
    pub id: String,
    pub library_id: String,
    pub library_name: String,
    pub user_id: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub invited_by: String,
    pub invited_by_name: String,
    /// `pending` | `accepted` | `declined` | `revoked`.
    pub status: String,
    pub created_at: i64,
    pub responded_at: Option<i64>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct LibraryRow {
    id: String,
    owner_id: String,
    name: String,
    description: String,
    cover_blob_hash: Option<String>,
    cover_blob_owner_id: Option<String>,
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
        "SELECT id, owner_id, name, description, cover_blob_hash, cover_blob_owner_id, \
         visibility, membership_policy, is_blocked, created_at, updated_at \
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
    let join_request_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM library_join_requests \
         WHERE library_id = ? AND user_id = ? \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(&library.id)
    .bind(&actor.user_id)
    .fetch_optional(db.pool())
    .await?;
    let has_pending_invitation: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM library_invitations \
         WHERE library_id = ? AND user_id = ? AND status = 'pending')",
    )
    .bind(&library.id)
    .bind(&actor.user_id)
    .fetch_one(db.pool())
    .await?;
    let owner_row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(&library.owner_id)
            .fetch_optional(db.pool())
            .await?;
    let (owner_name, owner_avatar_url) = match owner_row {
        Some((name, hash)) => (name, super::avatar_url(&library.owner_id, hash.as_deref())),
        None => (String::new(), None),
    };
    let follower_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM follows WHERE target_kind = 'library' AND target_id = ?",
    )
    .bind(&library.id)
    .fetch_one(db.pool())
    .await?;
    let is_following: bool = !actor.is_anonymous
        && sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM follows WHERE follower_id = ? \
             AND target_kind = 'library' AND target_id = ?)",
        )
        .bind(&actor.user_id)
        .bind(&library.id)
        .fetch_one(db.pool())
        .await?;
    let cover_url = library
        .cover_blob_hash
        .as_ref()
        .map(|_| format!("/api/v1/libraries/{}/cover", library.id));
    Ok(Library {
        is_owner: library.owner_id == actor.user_id && !actor.is_anonymous,
        owner_name,
        owner_avatar_url,
        follower_count,
        is_following,
        id: library.id,
        owner_id: library.owner_id,
        name: library.name,
        description: library.description,
        cover_blob_hash: library.cover_blob_hash,
        cover_url,
        visibility: library.visibility,
        membership_policy: library.membership_policy,
        member_count,
        section_count,
        content_count,
        is_member: ctx.is_member,
        is_responsible_whole: ctx.is_responsible_whole,
        responsible_section_ids: ctx.responsible_section_ids,
        join_request_status,
        has_pending_invitation,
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
        cover_blob_owner_id: None,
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
    Ok(
        list_libraries_page(db, actor, query, mine_only, None, limit)
            .await?
            .items,
    )
}

/// Cursor-paginated library list (B-08): one aggregated query for
/// the whole page (counts, owner identity, follow/member state) —
/// no per-row viewer-context or count queries.
pub async fn list_libraries_page(
    db: &Db,
    actor: &Actor,
    query: Option<&str>,
    mine_only: bool,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<Library>> {
    let pattern = format!("%{}%", query.unwrap_or("").trim());
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    #[derive(sqlx::FromRow)]
    struct ListRow {
        id: String,
        owner_id: String,
        owner_name: String,
        owner_avatar_hash: Option<String>,
        name: String,
        description: String,
        cover_blob_hash: Option<String>,
        visibility: String,
        membership_policy: String,
        member_count: i64,
        follower_count: i64,
        section_count: i64,
        content_count: i64,
        is_member: i64,
        is_following: i64,
        is_responsible_whole: i64,
        responsible_section_ids: Option<String>,
        join_request_status: Option<String>,
        has_pending_invitation: i64,
        created_at: i64,
        updated_at: i64,
    }
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT l.id, l.owner_id, u.display_name AS owner_name, \
         u.avatar_blob_hash AS owner_avatar_hash, l.name, l.description, \
         l.cover_blob_hash, l.visibility, l.membership_policy, \
         (SELECT COUNT(*) FROM library_members m WHERE m.library_id = l.id) AS member_count, \
         (SELECT COUNT(*) FROM follows f WHERE f.target_kind = 'library' AND f.target_id = l.id) AS follower_count, \
         (SELECT COUNT(*) FROM library_sections s WHERE s.library_id = l.id) AS section_count, \
         (SELECT COUNT(*) FROM library_content_references r WHERE r.library_id = l.id) AS content_count, \
         EXISTS(SELECT 1 FROM library_members m WHERE m.library_id = l.id AND m.user_id = ",
    );
    qb.push_bind(actor.user_id.clone());
    qb.push(") AS is_member, EXISTS(SELECT 1 FROM follows f WHERE f.follower_id = ");
    qb.push_bind(actor.user_id.clone());
    qb.push(
        " AND f.target_kind = 'library' AND f.target_id = l.id) AS is_following, \
         EXISTS(SELECT 1 FROM library_responsibilities rp WHERE rp.library_id = l.id \
                AND rp.user_id = ",
    );
    qb.push_bind(actor.user_id.clone());
    qb.push(
        " AND rp.section_id IS NULL) AS is_responsible_whole, \
         (SELECT GROUP_CONCAT(rp.section_id) FROM library_responsibilities rp \
          WHERE rp.library_id = l.id AND rp.user_id = ",
    );
    qb.push_bind(actor.user_id.clone());
    qb.push(
        " AND rp.section_id IS NOT NULL) AS responsible_section_ids, \
         (SELECT jr.status FROM library_join_requests jr \
          WHERE jr.library_id = l.id AND jr.user_id = ",
    );
    qb.push_bind(actor.user_id.clone());
    qb.push(
        " ORDER BY jr.created_at DESC, jr.id DESC LIMIT 1) AS join_request_status, \
         EXISTS(SELECT 1 FROM library_invitations i WHERE i.library_id = l.id \
                AND i.user_id = ",
    );
    qb.push_bind(actor.user_id.clone());
    qb.push(
        " AND i.status = 'pending') AS has_pending_invitation, \
         l.created_at, l.updated_at \
         FROM libraries l JOIN users u ON u.id = l.owner_id \
         WHERE (l.is_blocked = 0 OR ",
    );
    qb.push_bind(i64::from(actor.is_admin));
    qb.push(" = 1) AND (l.visibility = 'public' OR EXISTS(SELECT 1 FROM library_members m WHERE m.library_id = l.id AND m.user_id = ");
    qb.push_bind(actor.user_id.clone());
    qb.push(") OR ");
    qb.push_bind(i64::from(actor.is_admin));
    qb.push(" = 1) AND (");
    qb.push_bind(i64::from(mine_only));
    qb.push(" = 0 OR EXISTS(SELECT 1 FROM library_members m2 WHERE m2.library_id = l.id AND m2.user_id = ");
    qb.push_bind(actor.user_id.clone());
    qb.push(")) AND (l.name LIKE ");
    qb.push_bind(pattern.clone());
    qb.push(" OR l.description LIKE ");
    qb.push_bind(pattern);
    qb.push(")");
    if let Some(cursor) = &cursor {
        qb.push(" AND (l.created_at < ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" OR (l.created_at = ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" AND l.id < ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY l.created_at DESC, l.id DESC LIMIT ");
    qb.push_bind(page_size as i64 + 1);
    let rows: Vec<ListRow> = qb.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    Ok(Page {
        items: page
            .items
            .into_iter()
            .map(|row| Library {
                cover_url: row
                    .cover_blob_hash
                    .as_ref()
                    .map(|_| format!("/api/v1/libraries/{}/cover", row.id)),
                owner_avatar_url: super::avatar_url(
                    &row.owner_id,
                    row.owner_avatar_hash.as_deref(),
                ),
                is_owner: row.owner_id == actor.user_id && !actor.is_anonymous,
                is_member: row.is_member != 0,
                is_following: row.is_following != 0 && !actor.is_anonymous,
                is_responsible_whole: row.is_responsible_whole != 0,
                responsible_section_ids: row
                    .responsible_section_ids
                    .map(|joined| joined.split(',').map(str::to_string).collect())
                    .unwrap_or_default(),
                has_pending_invitation: row.has_pending_invitation != 0,
                id: row.id,
                owner_id: row.owner_id,
                owner_name: row.owner_name,
                name: row.name,
                description: row.description,
                cover_blob_hash: row.cover_blob_hash,
                visibility: row.visibility,
                membership_policy: row.membership_policy,
                member_count: row.member_count,
                follower_count: row.follower_count,
                section_count: row.section_count,
                content_count: row.content_count,
                join_request_status: row.join_request_status,
                created_at: row.created_at,
                updated_at: row.updated_at,
            })
            .collect(),
        next_page_token: page.next_page_token,
    })
}

/// Libraries that reference a node and are visible to the caller
/// (B-06). The caller must be able to read the node itself;
/// otherwise `NotFound` (no existence oracle). Only libraries the
/// caller may see are returned — public ones, plus their
/// memberships (anonymous callers see public ones only).
pub async fn node_libraries(
    db: &Db,
    actor: &Actor,
    node_kind: &str,
    node_id: &str,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<super::feed::LibrarySummary>> {
    if !matches!(node_kind, "file" | "folder") {
        return Err(AppError::validation_failed("library.invalid_node_kind"));
    }
    if !permissions::can(db, Some(actor), node_kind, node_id, Capability::Read).await? {
        return Err(AppError::NotFound);
    }
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT DISTINCT l.id, l.created_at FROM libraries l \
         JOIN library_content_references r ON r.library_id = l.id \
         WHERE r.node_kind = ",
    );
    qb.push_bind(node_kind.to_string());
    qb.push(" AND r.node_id = ");
    qb.push_bind(node_id.to_string());
    qb.push(" AND (l.is_blocked = 0 OR ");
    qb.push_bind(i64::from(actor.is_admin));
    qb.push(" = 1) AND (l.visibility = 'public' OR EXISTS(SELECT 1 FROM library_members m WHERE m.library_id = l.id AND m.user_id = ");
    qb.push_bind(actor.user_id.clone());
    qb.push(") OR ");
    qb.push_bind(i64::from(actor.is_admin));
    qb.push(" = 1)");
    if let Some(cursor) = &cursor {
        qb.push(" AND (l.created_at < ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" OR (l.created_at = ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" AND l.id < ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY l.created_at DESC, l.id DESC LIMIT ");
    qb.push_bind(page_size as i64 + 1);
    let rows: Vec<(String, i64)> = qb.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.1, row.0.clone()));
    let ids: Vec<String> = page.items.iter().map(|row| row.0.clone()).collect();
    let summaries = super::feed::load_library_summaries(db, actor, &ids).await?;
    Ok(Page {
        items: ids
            .iter()
            .filter_map(|id| summaries.get(id).cloned())
            .collect(),
        next_page_token: page.next_page_token,
    })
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
    match &req.name {
        PatchField::Absent => {}
        PatchField::Clear => return Err(AppError::validation_failed("library.invalid_name")),
        PatchField::Set(name) => library.name = validate_name(name, "library.invalid_name")?,
    }
    match &req.description {
        PatchField::Absent => {}
        PatchField::Clear => library.description = String::new(),
        PatchField::Set(description) => {
            library.description = validate_description(description)?;
        }
    }
    match &req.visibility {
        PatchField::Absent => {}
        PatchField::Clear => {
            return Err(AppError::validation_failed("library.invalid_visibility"));
        }
        PatchField::Set(visibility) => {
            library.visibility = validate_visibility(visibility)?.to_string();
        }
    }
    match &req.membership_policy {
        PatchField::Absent => {}
        PatchField::Clear => {
            return Err(AppError::validation_failed(
                "library.invalid_membership_policy",
            ));
        }
        PatchField::Set(policy) => {
            library.membership_policy = validate_membership_policy(policy)?.to_string();
        }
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

/// Join a library under the `open` policy. Visibility is respected:
/// an invisible library (members-only or moderation-blocked) answers
/// `NotFound` to non-members — knowing the id is not enough.
/// `approval` libraries take join requests instead; `invitation`
/// libraries admit through invitations. Idempotent for members.
pub async fn join_library(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
) -> AppResult<Library> {
    actor.require_authenticated()?;
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if ctx.is_member {
        return to_library_dto(db, actor, library, ctx).await;
    }
    match library.membership_policy.as_str() {
        "open" => {}
        "approval" => {
            return Err(AppError::validation_failed(
                "library.membership_requires_approval",
            ));
        }
        _ => {
            return Err(AppError::validation_failed(
                "library.membership_invitation_only",
            ));
        }
    }
    let joined = add_member(
        db,
        actor,
        meta,
        &library,
        &actor.user_id,
        "library.member_joined",
    )
    .await?;
    if joined {
        let mut tx = db.pool().begin().await?;
        super::notifications::notify_social(
            &mut tx,
            &library.owner_id,
            &actor.user_id,
            super::notifications::NotificationKind::LibraryMembership,
            "library",
            &library.id,
        )
        .await?;
        tx.commit().await?;
    }
    let ctx = viewer_context(db, actor, library_id).await?;
    to_library_dto(db, actor, library, ctx).await
}

/// Insert a membership row (idempotent), audit `action` as `actor`,
/// and record the join activity for `member_id` when a row was
/// actually inserted. Shared by open joins, approvals and accepted
/// invitations so every admission path behaves identically.
async fn add_member(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library: &LibraryRow,
    member_id: &str,
    action: &str,
) -> AppResult<bool> {
    let event = library_event(
        actor,
        meta,
        action,
        library,
        json!({ "user_id": member_id }),
    );
    let mut tx = db.pool().begin().await?;
    let inserted = sqlx::query(
        "INSERT OR IGNORE INTO library_members (library_id, user_id, joined_at) \
         VALUES (?, ?, ?)",
    )
    .bind(&library.id)
    .bind(member_id)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    audit_record(&mut tx, &event).await?;
    if inserted != 0 {
        super::feed::record(
            &mut tx,
            &NewActivity::new(member_id, ActivityType::LibraryJoined)
                .target("library", &library.id)
                .library(&library.id),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(inserted != 0)
}

/// Leave a library. The owner cannot leave (delete the library
/// or transfer ownership first). Leaving revokes derived access and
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
    Ok(list_members_page(db, actor, library_id, None, 200)
        .await?
        .items)
}

/// Cursor-paginated members (B-08), join order, one query.
pub async fn list_members_page(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<LibraryMember>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT m.user_id, u.display_name, u.avatar_blob_hash, m.joined_at, \
         EXISTS(SELECT 1 FROM library_responsibilities rp \
                WHERE rp.library_id = m.library_id AND rp.user_id = m.user_id \
                  AND rp.section_id IS NULL), \
         (SELECT GROUP_CONCAT(rp.section_id) FROM library_responsibilities rp \
          WHERE rp.library_id = m.library_id AND rp.user_id = m.user_id \
            AND rp.section_id IS NOT NULL) \
         FROM library_members m JOIN users u ON u.id = m.user_id \
         WHERE m.library_id = ",
    );
    qb.push_bind(library.id.clone());
    if let Some(cursor) = &cursor {
        qb.push(" AND (m.joined_at > ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" OR (m.joined_at = ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" AND m.user_id > ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY m.joined_at ASC, m.user_id ASC LIMIT ");
    qb.push_bind(page_size as i64 + 1);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(String, String, Option<String>, i64, i64, Option<String>)> =
        qb.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.3, row.0.clone()));
    Ok(Page {
        items: page
            .items
            .into_iter()
            .map(
                |(user_id, display_name, hash, joined_at, whole, sections)| LibraryMember {
                    avatar_url: super::avatar_url(&user_id, hash.as_deref()),
                    is_owner: library.owner_id == user_id,
                    user_id,
                    display_name,
                    joined_at,
                    is_responsible_whole: whole != 0,
                    responsible_section_ids: sections
                        .map(|joined| joined.split(',').map(str::to_string).collect())
                        .unwrap_or_default(),
                },
            )
            .collect(),
        next_page_token: page.next_page_token,
    })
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

/// List sections of a viewable library, in display order
/// (first page; see [`list_sections_page`]).
pub async fn list_sections(
    db: &Db,
    actor: &Actor,
    library_id: &str,
) -> AppResult<Vec<LibrarySection>> {
    Ok(list_sections_page(db, actor, library_id, None, None)
        .await?
        .items)
}

/// Cursor-paginated sections (Wave 3, §2.18), display order
/// `(position, id)`. The cursor key is the position, so reordering
/// sections mid-pagination may repeat/skip a section — acceptable
/// for an owner-managed, usually short list, and documented in
/// docs/api.md.
pub async fn list_sections_page(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<LibrarySection>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(SortedCursor::decode).transpose()?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT s.id, s.name, s.description, s.position, s.created_at, s.updated_at, \
         (SELECT COUNT(*) FROM library_content_references r WHERE r.section_id = s.id) \
         FROM library_sections s WHERE s.library_id = ",
    );
    qb.push_bind(library.id.clone());
    if let Some(cursor) = &cursor {
        qb.push(" AND (s.position > ");
        qb.push_bind(cursor.key_i64()?);
        qb.push(" OR (s.position = ");
        qb.push_bind(cursor.key_i64()?);
        qb.push(" AND s.id > ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY s.position ASC, s.id ASC LIMIT ");
    qb.push_bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(String, String, String, i64, i64, i64, i64)> =
        qb.build_query_as().fetch_all(db.pool()).await?;
    let has_more = rows.len() > page_size;
    let mut rows = rows;
    if has_more {
        rows.truncate(page_size);
    }
    let next_page_token = if has_more {
        rows.last().map(|row| {
            SortedCursor {
                key: serde_json::json!(row.3),
                id: row.0.clone(),
            }
            .encode()
        })
    } else {
        None
    };
    Ok(Page {
        items: rows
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
            .collect(),
        next_page_token,
    })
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
    req: &UpdateSectionRequest,
) -> AppResult<LibrarySection> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_scope(actor, &library, Some(section_id)) {
        return Err(AppError::Forbidden);
    }
    let existing: Option<(String, String, i64, i64)> = sqlx::query_as(
        "SELECT name, description, position, created_at FROM library_sections \
         WHERE id = ? AND library_id = ?",
    )
    .bind(section_id)
    .bind(&library.id)
    .fetch_optional(db.pool())
    .await?;
    let (old_name, old_description, old_position, created_at) =
        existing.ok_or(AppError::NotFound)?;
    let name = match &req.name {
        PatchField::Absent => old_name,
        PatchField::Clear => {
            return Err(AppError::validation_failed("library.invalid_section_name"));
        }
        PatchField::Set(name) => validate_name(name, "library.invalid_section_name")?,
    };
    let description = match &req.description {
        PatchField::Absent => old_description,
        PatchField::Clear => String::new(),
        PatchField::Set(description) => validate_description(description)?,
    };
    let position = match &req.position {
        PatchField::Absent => old_position,
        PatchField::Clear => {
            return Err(AppError::validation_failed(
                "library.invalid_section_position",
            ));
        }
        PatchField::Set(position) => *position,
    };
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

/// List responsible assignments of a viewable library
/// (first page; see [`list_responsibilities_page`]).
pub async fn list_responsibilities(
    db: &Db,
    actor: &Actor,
    library_id: &str,
) -> AppResult<Vec<Responsibility>> {
    Ok(
        list_responsibilities_page(db, actor, library_id, None, None)
            .await?
            .items,
    )
}

/// Cursor-paginated responsibilities (Wave 3, §2.18), assignment
/// order `(created_at, id)` ascending.
pub async fn list_responsibilities_page(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<Responsibility>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut qb = sqlx::QueryBuilder::new(
        "SELECT id, user_id, section_id, created_by, created_at \
         FROM library_responsibilities WHERE library_id = ",
    );
    qb.push_bind(library.id.clone());
    if let Some(cursor) = &cursor {
        qb.push(" AND (created_at > ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" OR (created_at = ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" AND id > ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY created_at ASC, id ASC LIMIT ");
    qb.push_bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(String, String, Option<String>, String, i64)> =
        qb.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.4, row.0.clone()));
    Ok(Page {
        items: page
            .items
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
            .collect(),
        next_page_token: page.next_page_token,
    })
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

/// List library content the caller can read (first page; see
/// [`list_content_page`]). Kept for internal callers/tests.
pub async fn list_content(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    section_id: Option<Option<&str>>,
    limit: i64,
) -> AppResult<Vec<ContentReference>> {
    Ok(
        list_content_page(db, actor, library_id, section_id, None, Some(limit))
            .await?
            .items,
    )
}

/// Cursor-paginated library content (Wave 3, §2.18/§2.21).
///
/// The section filter runs in SQL (it used to filter in memory
/// after a bounded fetch, silently underfilling pages). Rows are
/// then permission-filtered through the central engine — Selected
/// content never appears to non-members — so the scan continues in
/// bounded batches until the page fills or references run out;
/// the cursor always advances past scanned rows, so no row is
/// repeated or skipped across pages. Node metadata is loaded with
/// one joined query per batch instead of one query per reference
/// (the old N+1); the per-node `can(Read)` engine check remains
/// authoritative.
pub async fn list_content_page(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    section_id: Option<Option<&str>>,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<ContentReference>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let mut scan: Option<Cursor> = cursor.map(Cursor::decode).transpose()?;
    let mut out: Vec<ContentReference> = Vec::new();
    let mut next_page_token: Option<String> = None;
    loop {
        let batch = (page_size - out.len()) as i64 + crate::config::PAGE_OVERFETCH_ROWS;
        let mut qb = sqlx::QueryBuilder::new(
            "SELECT r.id, r.section_id, r.node_kind, r.node_id, r.added_by, r.created_at, \
             COALESCE(f.owner_id, d.owner_id), COALESCE(f.name, d.name), \
             COALESCE(f.sharing_mode, d.sharing_mode), \
             COALESCE(f.is_blocked, d.is_blocked), COALESCE(f.is_deleted, d.is_deleted) \
             FROM library_content_references r \
             LEFT JOIN files f ON r.node_kind = 'file' AND f.id = r.node_id \
             LEFT JOIN folders d ON r.node_kind = 'folder' AND d.id = r.node_id \
             WHERE r.library_id = ",
        );
        qb.push_bind(library.id.clone());
        match section_id {
            Some(None) => {
                qb.push(" AND r.section_id IS NULL");
            }
            Some(Some(wanted)) => {
                qb.push(" AND r.section_id = ");
                qb.push_bind(wanted.to_string());
            }
            None => {}
        }
        if let Some(cursor) = &scan {
            qb.push(" AND (r.created_at < ");
            qb.push_bind(cursor.created_at_ms);
            qb.push(" OR (r.created_at = ");
            qb.push_bind(cursor.created_at_ms);
            qb.push(" AND r.id < ");
            qb.push_bind(cursor.id.clone());
            qb.push("))");
        }
        qb.push(" ORDER BY r.created_at DESC, r.id DESC LIMIT ");
        qb.push_bind(batch);
        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            String,
            Option<String>,
            String,
            String,
            String,
            i64,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<i64>,
        )> = qb.build_query_as().fetch_all(db.pool()).await?;
        let exhausted = (rows.len() as i64) < batch;
        let mut last_scanned: Option<Cursor> = None;
        for row in rows {
            let (id, ref_section_id, node_kind, node_id, added_by, created_at) =
                (row.0, row.1, row.2, row.3, row.4, row.5);
            last_scanned = Some(Cursor {
                created_at_ms: created_at,
                id: id.clone(),
            });
            let (Some(owner_id), Some(name), Some(mode)) = (row.6, row.7, row.8) else {
                continue; // node row gone; reference is dangling
            };
            if row.9.unwrap_or(0) != 0 || row.10.unwrap_or(0) != 0 {
                continue; // blocked or trashed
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
                node_name: name,
                node_owner_id: owner_id,
                sharing_mode: SharingMode::from_db_value(&mode)?,
                added_by,
                created_at,
            });
            if out.len() == page_size {
                break;
            }
        }
        if out.len() == page_size {
            // More may follow unless the batch was exhausted exactly
            // at the page boundary; the cursor resumes after the
            // last scanned reference either way.
            if !exhausted {
                next_page_token = last_scanned.map(|c| c.encode());
            }
            break;
        }
        if exhausted {
            break;
        }
        scan = last_scanned;
    }
    Ok(Page {
        items: out,
        next_page_token,
    })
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

// ---------------------------------------------------------------------------
// Membership workflow: approval requests, invitations, ownership
// transfer, cover image (gap closure; decision #1 mechanism).
// ---------------------------------------------------------------------------

type JoinRequestRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<i64>,
    Option<String>,
);

fn to_join_request(row: JoinRequestRow) -> LibraryJoinRequest {
    let (
        id,
        library_id,
        library_name,
        user_id,
        display_name,
        message,
        status,
        created_at,
        decided_by,
        decided_at,
        avatar_hash,
    ) = row;
    LibraryJoinRequest {
        avatar_url: super::avatar_url(&user_id, avatar_hash.as_deref()),
        id,
        library_id,
        library_name,
        user_id,
        display_name,
        message,
        status,
        created_at,
        decided_by,
        decided_at,
    }
}

const JOIN_REQUEST_SELECT: &str = "SELECT r.id, r.library_id, l.name, r.user_id, \
    u.display_name, r.message, r.status, r.created_at, r.decided_by, r.decided_at, \
    u.avatar_blob_hash \
    FROM library_join_requests r \
    JOIN libraries l ON l.id = r.library_id \
    JOIN users u ON u.id = r.user_id";

/// Request to join an `approval`-policy library. The library must be
/// viewable (invisible libraries answer `NotFound`); members and
/// other policies are rejected with a validation error. Idempotent
/// while a request is pending; a decided request may be re-filed.
pub async fn request_join(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &JoinRequestBody,
) -> AppResult<LibraryJoinRequest> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if ctx.is_member {
        return Err(AppError::validation_failed("library.already_member"));
    }
    if library.membership_policy != "approval" {
        return Err(AppError::validation_failed(
            "library.membership_not_approval",
        ));
    }
    if req.message.chars().count() > LIBRARY_DESCRIPTION_MAX_CHARS {
        return Err(AppError::validation_failed("library.message_too_long"));
    }
    if let Some(existing) = pending_join_request(db, library_id, &actor.user_id).await? {
        return Ok(existing);
    }
    let id = Id::new().to_string();
    let event = library_event(
        actor,
        meta,
        "library.join_requested",
        &library,
        json!({ "request_id": id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO library_join_requests \
         (id, library_id, user_id, message, status, created_at) \
         VALUES (?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&id)
    .bind(library_id)
    .bind(&actor.user_id)
    .bind(req.message.trim())
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    // Notify owner + whole-library responsibles (B-09).
    let deciders: Vec<String> = sqlx::query_scalar(
        "SELECT user_id FROM library_responsibilities \
         WHERE library_id = ? AND section_id IS NULL",
    )
    .bind(library_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut recipients = vec![library.owner_id.clone()];
    for decider in deciders {
        if !recipients.contains(&decider) {
            recipients.push(decider);
        }
    }
    for recipient in recipients {
        super::notifications::notify_social(
            &mut tx,
            &recipient,
            &actor.user_id,
            super::notifications::NotificationKind::LibraryJoinRequest,
            "library",
            library_id,
        )
        .await?;
    }
    tx.commit().await?;
    pending_join_request(db, library_id, &actor.user_id)
        .await?
        .ok_or(AppError::Internal)
}

async fn pending_join_request(
    db: &Db,
    library_id: &str,
    user_id: &str,
) -> AppResult<Option<LibraryJoinRequest>> {
    let row: Option<JoinRequestRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{JOIN_REQUEST_SELECT} WHERE r.library_id = ? AND r.user_id = ? AND r.status = 'pending'"
    )))
    .bind(library_id)
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row.map(to_join_request))
}

/// List join requests for deciders (first page; see
/// [`list_join_requests_page`]).
pub async fn list_join_requests(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    status: Option<&str>,
) -> AppResult<Vec<LibraryJoinRequest>> {
    Ok(
        list_join_requests_page(db, actor, library_id, status, None, None)
            .await?
            .items,
    )
}

/// Cursor-paginated join requests for deciders (owner, admin, or
/// whole-library responsible). `status` filters; default `pending`.
/// Oldest first — deciders work the queue in arrival order.
pub async fn list_join_requests_page(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<LibraryJoinRequest>> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut sql = format!("{JOIN_REQUEST_SELECT} WHERE r.library_id = ? AND r.status = ?");
    if cursor.is_some() {
        sql.push_str(" AND (r.created_at > ? OR (r.created_at = ? AND r.id > ?))");
    }
    sql.push_str(" ORDER BY r.created_at ASC, r.id ASC LIMIT ?");
    let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(library_id)
        .bind(status.unwrap_or("pending"));
    if let Some(cursor) = &cursor {
        query = query
            .bind(cursor.created_at_ms)
            .bind(cursor.created_at_ms)
            .bind(&cursor.id);
    }
    let rows: Vec<JoinRequestRow> = query
        .bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS)
        .fetch_all(db.pool())
        .await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.7, row.0.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_join_request).collect(),
        next_page_token: page.next_page_token,
    })
}

/// The caller's own join requests (first page).
pub async fn my_join_requests(db: &Db, actor: &Actor) -> AppResult<Vec<LibraryJoinRequest>> {
    Ok(my_join_requests_page(db, actor, None, None).await?.items)
}

/// Cursor-paginated own join requests, newest first.
pub async fn my_join_requests_page(
    db: &Db,
    actor: &Actor,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<LibraryJoinRequest>> {
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut sql = format!("{JOIN_REQUEST_SELECT} WHERE r.user_id = ?");
    if cursor.is_some() {
        sql.push_str(" AND (r.created_at < ? OR (r.created_at = ? AND r.id < ?))");
    }
    sql.push_str(" ORDER BY r.created_at DESC, r.id DESC LIMIT ?");
    let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(&actor.user_id);
    if let Some(cursor) = &cursor {
        query = query
            .bind(cursor.created_at_ms)
            .bind(cursor.created_at_ms)
            .bind(&cursor.id);
    }
    let rows: Vec<JoinRequestRow> = query
        .bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS)
        .fetch_all(db.pool())
        .await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.7, row.0.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_join_request).collect(),
        next_page_token: page.next_page_token,
    })
}

/// Approve or reject a pending join request (owner, admin, or
/// whole-library responsible). Approval admits the requester through
/// the same path as an open join; the decision is audited.
pub async fn decide_join_request(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    request_id: &str,
    approve: bool,
) -> AppResult<LibraryJoinRequest> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let row: Option<JoinRequestRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{JOIN_REQUEST_SELECT} WHERE r.library_id = ? AND r.id = ?"
    )))
    .bind(library_id)
    .bind(request_id)
    .fetch_optional(db.pool())
    .await?;
    let request = row.map(to_join_request).ok_or(AppError::NotFound)?;
    if request.status != "pending" {
        return Err(AppError::validation_failed("library.join_request_decided"));
    }
    let now = now_epoch_ms();
    let status = if approve { "approved" } else { "rejected" };
    let event = library_event(
        actor,
        meta,
        if approve {
            "library.join_approved"
        } else {
            "library.join_rejected"
        },
        &library,
        json!({ "request_id": request_id, "user_id": request.user_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE library_join_requests SET status = ?, decided_by = ?, decided_at = ? \
         WHERE id = ? AND status = 'pending'",
    )
    .bind(status)
    .bind(&actor.user_id)
    .bind(now)
    .bind(request_id)
    .execute(&mut *tx)
    .await?;
    if approve {
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO library_members (library_id, user_id, joined_at) \
             VALUES (?, ?, ?)",
        )
        .bind(library_id)
        .bind(&request.user_id)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted != 0 {
            super::feed::record(
                &mut tx,
                &NewActivity::new(&request.user_id, ActivityType::LibraryJoined)
                    .target("library", library_id)
                    .library(library_id),
            )
            .await?;
        }
    }
    audit_record(&mut tx, &event).await?;
    super::notifications::notify_social(
        &mut tx,
        &request.user_id,
        &actor.user_id,
        super::notifications::NotificationKind::LibraryMembership,
        "library",
        library_id,
    )
    .await?;
    tx.commit().await?;
    let row: Option<JoinRequestRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{JOIN_REQUEST_SELECT} WHERE r.id = ?"
    )))
    .bind(request_id)
    .fetch_optional(db.pool())
    .await?;
    row.map(to_join_request).ok_or(AppError::Internal)
}

/// Cancel the caller's own pending join request.
pub async fn cancel_join_request(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
) -> AppResult<()> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let event = library_event(
        actor,
        meta,
        "library.join_request_cancelled",
        &library,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    let updated = sqlx::query(
        "UPDATE library_join_requests SET status = 'cancelled', decided_at = ? \
         WHERE library_id = ? AND user_id = ? AND status = 'pending'",
    )
    .bind(now_epoch_ms())
    .bind(library_id)
    .bind(&actor.user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(AppError::NotFound);
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

type InvitationRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<i64>,
    Option<String>,
);

fn to_invitation(row: InvitationRow) -> LibraryInvitation {
    LibraryInvitation {
        id: row.0,
        library_id: row.1,
        library_name: row.2,
        avatar_url: super::avatar_url(&row.3, row.10.as_deref()),
        user_id: row.3,
        display_name: row.4,
        invited_by: row.5,
        invited_by_name: row.6,
        status: row.7,
        created_at: row.8,
        responded_at: row.9,
    }
}

const INVITATION_SELECT: &str = "SELECT i.id, i.library_id, l.name, i.user_id, \
    u.display_name, i.invited_by, inv.display_name, i.status, i.created_at, \
    i.responded_at, u.avatar_blob_hash \
    FROM library_invitations i \
    JOIN libraries l ON l.id = i.library_id \
    JOIN users u ON u.id = i.user_id \
    JOIN users inv ON inv.id = i.invited_by";

/// Invite a user to the library (owner, admin, or whole-library
/// responsible). Invitations are the admission path for the
/// `invitation` policy and a manager override under `approval` /
/// `open` (documented default). The invitee must exist, not already
/// be a member, and not be in a blocking relationship with the
/// inviter. Idempotent while pending.
pub async fn invite_member(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &InviteMemberRequest,
) -> AppResult<LibraryInvitation> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let invitee_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
            .bind(&req.user_id)
            .fetch_one(db.pool())
            .await?;
    if !invitee_exists {
        return Err(AppError::NotFound);
    }
    let invitee_ctx = viewer_context(db, &Actor::new(&req.user_id, false), library_id).await?;
    if invitee_ctx.is_member {
        return Err(AppError::validation_failed("library.already_member"));
    }
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_blocks \
         WHERE (blocker_id = ? AND blocked_id = ?) \
            OR (blocker_id = ? AND blocked_id = ?))",
    )
    .bind(&actor.user_id)
    .bind(&req.user_id)
    .bind(&req.user_id)
    .bind(&actor.user_id)
    .fetch_one(db.pool())
    .await?;
    if blocked {
        return Err(AppError::validation_failed("library.invite_blocked"));
    }
    if let Some(existing) = pending_invitation(db, library_id, &req.user_id).await? {
        return Ok(existing);
    }
    let id = Id::new().to_string();
    let event = library_event(
        actor,
        meta,
        "library.member_invited",
        &library,
        json!({ "invitation_id": id, "user_id": req.user_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO library_invitations \
         (id, library_id, user_id, invited_by, status, created_at) \
         VALUES (?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&id)
    .bind(library_id)
    .bind(&req.user_id)
    .bind(&actor.user_id)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    super::notifications::notify_social(
        &mut tx,
        &req.user_id,
        &actor.user_id,
        super::notifications::NotificationKind::LibraryInvitation,
        "library",
        library_id,
    )
    .await?;
    tx.commit().await?;
    pending_invitation(db, library_id, &req.user_id)
        .await?
        .ok_or(AppError::Internal)
}

async fn pending_invitation(
    db: &Db,
    library_id: &str,
    user_id: &str,
) -> AppResult<Option<LibraryInvitation>> {
    let row: Option<InvitationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{INVITATION_SELECT} WHERE i.library_id = ? AND i.user_id = ? AND i.status = 'pending'"
    )))
    .bind(library_id)
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row.map(to_invitation))
}

/// List a library's invitations (first page; managers only).
pub async fn list_invitations(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    status: Option<&str>,
) -> AppResult<Vec<LibraryInvitation>> {
    Ok(
        list_invitations_page(db, actor, library_id, status, None, None)
            .await?
            .items,
    )
}

/// Cursor-paginated library invitations (managers only), oldest
/// first. Default status `pending`.
pub async fn list_invitations_page(
    db: &Db,
    actor: &Actor,
    library_id: &str,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<LibraryInvitation>> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut sql = format!("{INVITATION_SELECT} WHERE i.library_id = ? AND i.status = ?");
    if cursor.is_some() {
        sql.push_str(" AND (i.created_at > ? OR (i.created_at = ? AND i.id > ?))");
    }
    sql.push_str(" ORDER BY i.created_at ASC, i.id ASC LIMIT ?");
    let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(library_id)
        .bind(status.unwrap_or("pending"));
    if let Some(cursor) = &cursor {
        query = query
            .bind(cursor.created_at_ms)
            .bind(cursor.created_at_ms)
            .bind(&cursor.id);
    }
    let rows: Vec<InvitationRow> = query
        .bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS)
        .fetch_all(db.pool())
        .await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.8, row.0.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_invitation).collect(),
        next_page_token: page.next_page_token,
    })
}

/// Revoke a pending invitation (managers only).
pub async fn revoke_invitation(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    invitation_id: &str,
) -> AppResult<()> {
    let (library, ctx) = require_viewable(db, actor, library_id).await?;
    if !ctx.manages_whole(actor, &library) {
        return Err(AppError::Forbidden);
    }
    let event = library_event(
        actor,
        meta,
        "library.invitation_revoked",
        &library,
        json!({ "invitation_id": invitation_id }),
    );
    let mut tx = db.pool().begin().await?;
    let updated = sqlx::query(
        "UPDATE library_invitations SET status = 'revoked', responded_at = ? \
         WHERE id = ? AND library_id = ? AND status = 'pending'",
    )
    .bind(now_epoch_ms())
    .bind(invitation_id)
    .bind(library_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(AppError::NotFound);
    }
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// The caller's pending invitations. An invitation reveals the
/// library's name to the invitee even when the library is
/// members-only — that is the point of inviting.
pub async fn my_invitations(db: &Db, actor: &Actor) -> AppResult<Vec<LibraryInvitation>> {
    Ok(my_invitations_page(db, actor, None, None).await?.items)
}

/// Cursor-paginated own pending invitations, newest first.
pub async fn my_invitations_page(
    db: &Db,
    actor: &Actor,
    cursor: Option<&str>,
    limit: Option<i64>,
) -> AppResult<Page<LibraryInvitation>> {
    let page_size =
        crate::types::clamp_page_size(limit, i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut sql = format!(
        "{INVITATION_SELECT} WHERE i.user_id = ? AND i.status = 'pending' AND l.is_blocked = 0"
    );
    if cursor.is_some() {
        sql.push_str(" AND (i.created_at < ? OR (i.created_at = ? AND i.id < ?))");
    }
    sql.push_str(" ORDER BY i.created_at DESC, i.id DESC LIMIT ?");
    let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(&actor.user_id);
    if let Some(cursor) = &cursor {
        query = query
            .bind(cursor.created_at_ms)
            .bind(cursor.created_at_ms)
            .bind(&cursor.id);
    }
    let rows: Vec<InvitationRow> = query
        .bind(page_size as i64 + crate::config::PAGE_OVERFETCH_ROWS)
        .fetch_all(db.pool())
        .await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.8, row.0.clone()));
    Ok(Page {
        items: page.items.into_iter().map(to_invitation).collect(),
        next_page_token: page.next_page_token,
    })
}

/// Accept or decline the caller's pending invitation. Accepting
/// admits the caller through the same path as an open join and works
/// for members-only libraries (the invitation is the visibility
/// exception). A moderation-blocked library cannot be joined.
pub async fn respond_invitation(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    invitation_id: &str,
    accept: bool,
) -> AppResult<LibraryInvitation> {
    let row: Option<InvitationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{INVITATION_SELECT} WHERE i.id = ? AND i.user_id = ?"
    )))
    .bind(invitation_id)
    .bind(&actor.user_id)
    .fetch_optional(db.pool())
    .await?;
    let invitation = row.map(to_invitation).ok_or(AppError::NotFound)?;
    if invitation.status != "pending" {
        return Err(AppError::validation_failed("library.invitation_answered"));
    }
    let library = load_library(db, &invitation.library_id)
        .await?
        .ok_or(AppError::NotFound)?;
    if library.is_blocked != 0 && !actor.is_admin {
        return Err(AppError::NotFound);
    }
    let now = now_epoch_ms();
    let status = if accept { "accepted" } else { "declined" };
    let event = library_event(
        actor,
        meta,
        if accept {
            "library.invitation_accepted"
        } else {
            "library.invitation_declined"
        },
        &library,
        json!({ "invitation_id": invitation_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE library_invitations SET status = ?, responded_at = ? \
         WHERE id = ? AND status = 'pending'",
    )
    .bind(status)
    .bind(now)
    .bind(invitation_id)
    .execute(&mut *tx)
    .await?;
    if accept {
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO library_members (library_id, user_id, joined_at) \
             VALUES (?, ?, ?)",
        )
        .bind(&library.id)
        .bind(&actor.user_id)
        .bind(now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted != 0 {
            super::feed::record(
                &mut tx,
                &NewActivity::new(&actor.user_id, ActivityType::LibraryJoined)
                    .target("library", &library.id)
                    .library(&library.id),
            )
            .await?;
        }
    }
    audit_record(&mut tx, &event).await?;
    if accept {
        super::notifications::notify_social(
            &mut tx,
            &library.owner_id,
            &actor.user_id,
            super::notifications::NotificationKind::LibraryMembership,
            "library",
            &library.id,
        )
        .await?;
    }
    tx.commit().await?;
    let row: Option<InvitationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{INVITATION_SELECT} WHERE i.id = ?"
    )))
    .bind(invitation_id)
    .fetch_optional(db.pool())
    .await?;
    row.map(to_invitation).ok_or(AppError::Internal)
}

/// Transfer ownership to an existing member (owner or admin). The
/// previous owner stays a member; responsibilities are preserved
/// exactly as they are.
pub async fn transfer_ownership(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    req: &TransferOwnershipRequest,
) -> AppResult<Library> {
    let (mut library, _ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    if library.owner_id == req.user_id {
        return Err(AppError::validation_failed("library.already_owner"));
    }
    let target_is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM library_members WHERE library_id = ? AND user_id = ?)",
    )
    .bind(library_id)
    .bind(&req.user_id)
    .fetch_one(db.pool())
    .await?;
    if !target_is_member {
        return Err(AppError::validation_failed(
            "library.transfer_target_not_member",
        ));
    }
    let event = library_event(
        actor,
        meta,
        "library.ownership_transferred",
        &library,
        json!({ "from_user_id": library.owner_id, "to_user_id": req.user_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE libraries SET owner_id = ?, updated_at = ? WHERE id = ?")
        .bind(&req.user_id)
        .bind(now_epoch_ms())
        .bind(library_id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    library.owner_id = req.user_id.clone();
    let ctx = viewer_context(db, actor, library_id).await?;
    to_library_dto(db, actor, library, ctx).await
}

/// Store a library cover image (owner or admin), following the
/// avatar pattern: image sniffed by magic, size-capped by the
/// caller-provided cap (the configured avatar cap), bytes in the
/// blob store with a refcounted row owned by the uploader.
pub async fn set_cover(
    db: &Db,
    blobs: &impl BlobStore,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
    bytes: &[u8],
    max_bytes: u64,
) -> AppResult<Library> {
    let (mut library, ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(AppError::PayloadTooLarge);
    }
    let is_image = infer::get(bytes).is_some_and(|kind| kind.mime_type().starts_with("image/"));
    if !is_image {
        return Err(AppError::validation_failed("library.cover_not_image"));
    }
    let hash = hash_bytes(bytes);
    let sha256 = sha256_hex(bytes);
    blobs
        .put(&hash, Box::pin(std::io::Cursor::new(bytes.to_vec())))
        .await?;
    let event = library_event(actor, meta, "library.cover_updated", &library, json!({}));
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO blobs (owner_id, hash, size_bytes, ref_count, sha256, created_at) \
         VALUES (?, ?, ?, 1, ?, ?) \
         ON CONFLICT(owner_id, hash) DO UPDATE SET ref_count = ref_count + 1",
    )
    .bind(&actor.user_id)
    .bind(&hash)
    .bind(i64::try_from(bytes.len()).unwrap_or(i64::MAX))
    .bind(&sha256)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?;
    if let (Some(old_hash), Some(old_owner)) =
        (&library.cover_blob_hash, &library.cover_blob_owner_id)
    {
        release_cover_blob(&mut tx, old_owner, old_hash).await?;
    }
    sqlx::query(
        "UPDATE libraries SET cover_blob_hash = ?, cover_blob_owner_id = ?, \
         updated_at = ? WHERE id = ?",
    )
    .bind(&hash)
    .bind(&actor.user_id)
    .bind(now_epoch_ms())
    .bind(library_id)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    library.cover_blob_hash = Some(hash);
    library.cover_blob_owner_id = Some(actor.user_id.clone());
    to_library_dto(db, actor, library, ctx).await
}

async fn release_cover_blob(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    owner_id: &str,
    hash: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE blobs SET ref_count = ref_count - 1 \
         WHERE owner_id = ? AND hash = ? AND ref_count > 0",
    )
    .bind(owner_id)
    .bind(hash)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Read cover bytes for a viewable library (`None` when unset or
/// the blob is missing). MIME sniffed at serve time.
pub async fn cover_bytes(
    db: &Db,
    blobs: &impl BlobStore,
    actor: &Actor,
    library_id: &str,
) -> AppResult<Option<(Vec<u8>, String)>> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    let Some(hash) = library.cover_blob_hash else {
        return Ok(None);
    };
    let Some(stream) = blobs.get(&hash).await? else {
        return Ok(None);
    };
    use futures::StreamExt;
    let mut bytes = Vec::new();
    let mut stream = stream;
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk?);
    }
    let mime = infer::get(&bytes)
        .map(|kind| kind.mime_type().to_string())
        .unwrap_or_else(|| "application/octet-stream".to_string());
    Ok(Some((bytes, mime)))
}

/// Remove the cover (owner or admin). No-op success when unset.
pub async fn delete_cover(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    library_id: &str,
) -> AppResult<()> {
    let (library, _ctx) = require_viewable(db, actor, library_id).await?;
    require_owner_or_admin(actor, &library)?;
    let event = library_event(actor, meta, "library.cover_removed", &library, json!({}));
    let (Some(old_hash), Some(old_owner)) = (library.cover_blob_hash, library.cover_blob_owner_id)
    else {
        return Ok(());
    };
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "UPDATE libraries SET cover_blob_hash = NULL, cover_blob_owner_id = NULL, \
         updated_at = ? WHERE id = ?",
    )
    .bind(now_epoch_ms())
    .bind(library_id)
    .execute(&mut *tx)
    .await?;
    release_cover_blob(&mut tx, &old_owner, &old_hash).await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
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
    fn policy_req(name: &str, visibility: &str, policy: &str) -> CreateLibraryRequest {
        CreateLibraryRequest {
            name: name.to_string(),
            description: String::new(),
            visibility: Some(visibility.to_string()),
            membership_policy: Some(policy.to_string()),
        }
    }

    #[tokio::test]
    async fn approval_workflow_admits_only_after_decision() {
        let db = test_db().await;
        for u in ["owner-1", "hopeful-1", "hopeful-2", "resp-1"] {
            seed_user(&db, u).await;
        }
        let owner = Actor::new("owner-1", false);
        let meta = RequestMeta::default();
        let library = create_library(
            &db,
            &owner,
            &meta,
            &policy_req("Club", "public", "approval"),
        )
        .await
        .expect("create");
        // Direct join is refused; a request is the path.
        let hopeful = Actor::new("hopeful-1", false);
        assert!(
            join_library(&db, &hopeful, &meta, &library.id)
                .await
                .is_err()
        );
        let request = request_join(
            &db,
            &hopeful,
            &meta,
            &library.id,
            &JoinRequestBody::default(),
        )
        .await
        .expect("request");
        assert_eq!(request.status, "pending");
        // Idempotent while pending; not yet a member.
        let again = request_join(
            &db,
            &hopeful,
            &meta,
            &library.id,
            &JoinRequestBody::default(),
        )
        .await
        .expect("re-request");
        assert_eq!(again.id, request.id);
        assert!(
            !get_library(&db, &hopeful, &library.id)
                .await
                .expect("view")
                .is_member
        );
        // A non-manager cannot decide.
        assert!(
            decide_join_request(&db, &hopeful, &meta, &library.id, &request.id, true)
                .await
                .is_err()
        );
        // Whole-library responsible can decide (assign first: auto-member).
        assign_responsible(
            &db,
            &owner,
            &meta,
            &library.id,
            &AssignResponsibleRequest {
                user_id: "resp-1".to_string(),
                section_id: None,
            },
        )
        .await
        .expect("assign responsible");
        let resp = Actor::new("resp-1", false);
        let pending = list_join_requests(&db, &resp, &library.id, None)
            .await
            .expect("list pending");
        assert_eq!(pending.len(), 1);
        let decided = decide_join_request(&db, &resp, &meta, &library.id, &request.id, true)
            .await
            .expect("approve");
        assert_eq!(decided.status, "approved");
        assert!(
            get_library(&db, &hopeful, &library.id)
                .await
                .expect("view")
                .is_member
        );
        // Rejection path + re-file after rejection.
        let hopeful2 = Actor::new("hopeful-2", false);
        let req2 = request_join(
            &db,
            &hopeful2,
            &meta,
            &library.id,
            &JoinRequestBody::default(),
        )
        .await
        .expect("request 2");
        decide_join_request(&db, &owner, &meta, &library.id, &req2.id, false)
            .await
            .expect("reject");
        assert!(
            !get_library(&db, &hopeful2, &library.id)
                .await
                .expect("view")
                .is_member
        );
        let refiled = request_join(
            &db,
            &hopeful2,
            &meta,
            &library.id,
            &JoinRequestBody::default(),
        )
        .await
        .expect("re-file");
        assert_ne!(refiled.id, req2.id);
        cancel_join_request(&db, &hopeful2, &meta, &library.id)
            .await
            .expect("cancel");
    }

    #[tokio::test]
    async fn invitation_workflow_and_members_only_join_fix() {
        let db = test_db().await;
        for u in ["owner-1", "guest-1", "guest-2", "outsider-1"] {
            seed_user(&db, u).await;
        }
        let owner = Actor::new("owner-1", false);
        let meta = RequestMeta::default();
        // Members-only + open: knowing the id must NOT admit (gap fix).
        let open_secret = create_library(
            &db,
            &owner,
            &meta,
            &policy_req("Secret Open", "members", "open"),
        )
        .await
        .expect("create secret open");
        let outsider = Actor::new("outsider-1", false);
        let err = join_library(&db, &outsider, &meta, &open_secret.id).await;
        assert!(
            matches!(err, Err(AppError::NotFound)),
            "invisible library join must be NotFound: {err:?}"
        );
        // Members-only + invitation: invite, accept, member.
        let library = create_library(
            &db,
            &owner,
            &meta,
            &policy_req("Secret Club", "members", "invitation"),
        )
        .await
        .expect("create");
        assert!(
            join_library(&db, &outsider, &meta, &library.id)
                .await
                .is_err()
        );
        let guest = Actor::new("guest-1", false);
        let invitation = invite_member(
            &db,
            &owner,
            &meta,
            &library.id,
            &InviteMemberRequest {
                user_id: "guest-1".to_string(),
            },
        )
        .await
        .expect("invite");
        let mine = my_invitations(&db, &guest).await.expect("my invitations");
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].library_name, "Secret Club");
        // Someone else cannot answer it.
        assert!(
            respond_invitation(&db, &outsider, &meta, &invitation.id, true)
                .await
                .is_err()
        );
        let accepted = respond_invitation(&db, &guest, &meta, &invitation.id, true)
            .await
            .expect("accept");
        assert_eq!(accepted.status, "accepted");
        assert!(
            get_library(&db, &guest, &library.id)
                .await
                .expect("view")
                .is_member
        );
        // Decline + revoke paths.
        let guest2 = Actor::new("guest-2", false);
        let inv2 = invite_member(
            &db,
            &owner,
            &meta,
            &library.id,
            &InviteMemberRequest {
                user_id: "guest-2".to_string(),
            },
        )
        .await
        .expect("invite 2");
        respond_invitation(&db, &guest2, &meta, &inv2.id, false)
            .await
            .expect("decline");
        assert!(get_library(&db, &guest2, &library.id).await.is_err());
        let inv3 = invite_member(
            &db,
            &owner,
            &meta,
            &library.id,
            &InviteMemberRequest {
                user_id: "guest-2".to_string(),
            },
        )
        .await
        .expect("invite 3");
        revoke_invitation(&db, &owner, &meta, &library.id, &inv3.id)
            .await
            .expect("revoke");
        assert!(my_invitations(&db, &guest2).await.expect("mine").is_empty());
    }

    #[tokio::test]
    async fn ownership_transfer_and_cover() {
        let db = test_db().await;
        for u in ["owner-1", "member-1", "outsider-1"] {
            seed_user(&db, u).await;
        }
        let owner = Actor::new("owner-1", false);
        let member = Actor::new("member-1", false);
        let meta = RequestMeta::default();
        let library = create_library(&db, &owner, &meta, &create_req("Transferable"))
            .await
            .expect("create");
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("join");
        // Non-member target rejected; member target succeeds.
        assert!(
            transfer_ownership(
                &db,
                &owner,
                &meta,
                &library.id,
                &TransferOwnershipRequest {
                    user_id: "outsider-1".to_string()
                }
            )
            .await
            .is_err()
        );
        let transferred = transfer_ownership(
            &db,
            &owner,
            &meta,
            &library.id,
            &TransferOwnershipRequest {
                user_id: "member-1".to_string(),
            },
        )
        .await
        .expect("transfer");
        assert_eq!(transferred.owner_id, "member-1");
        // Old owner stays a member and may now leave.
        let old_view = get_library(&db, &owner, &library.id).await.expect("view");
        assert!(old_view.is_member && !old_view.is_owner);
        leave_library(&db, &owner, &meta, &library.id)
            .await
            .expect("old owner leaves");
        // Cover: PNG round-trip, non-image rejected, delete clears.
        const PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let dir = std::env::temp_dir().join(format!("khetm-cover-test-{}", Id::new()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let blobs = crate::storage::LocalBlobStore::new(dir.join("blobs"));
        assert!(
            set_cover(
                &db,
                &blobs,
                &member,
                &meta,
                &library.id,
                b"not an image",
                5_000_000
            )
            .await
            .is_err()
        );
        let with_cover = set_cover(&db, &blobs, &member, &meta, &library.id, PNG_1X1, 5_000_000)
            .await
            .expect("set cover");
        assert_eq!(
            with_cover.cover_url.as_deref(),
            Some(format!("/api/v1/libraries/{}/cover", library.id).as_str())
        );
        let (bytes, mime) = cover_bytes(&db, &blobs, &member, &library.id)
            .await
            .expect("read cover")
            .expect("cover exists");
        assert_eq!(bytes, PNG_1X1);
        assert_eq!(mime, "image/png");
        delete_cover(&db, &member, &meta, &library.id)
            .await
            .expect("delete cover");
        assert!(
            cover_bytes(&db, &blobs, &member, &library.id)
                .await
                .expect("read")
                .is_none()
        );
    }

    #[tokio::test]
    async fn node_libraries_are_authorization_aware_and_libraries_paginate() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        seed_user(&db, "bob").await;
        seed_file(&db, "alice", "pub-file", "public").await;
        seed_file(&db, "alice", "priv-file", "private").await;
        let alice = Actor::new("alice", false);
        let bob = Actor::new("bob", false);
        let anon = Actor::anonymous();
        let meta = RequestMeta::default();

        let public_lib = create_library(&db, &alice, &meta, &create_req("Public Lib"))
            .await
            .expect("public lib");
        let members_lib = create_library(
            &db,
            &alice,
            &meta,
            &CreateLibraryRequest {
                name: "Members Lib".to_string(),
                description: String::new(),
                visibility: Some("members".to_string()),
                membership_policy: Some("invitation".to_string()),
            },
        )
        .await
        .expect("members lib");
        for library in [&public_lib, &members_lib] {
            add_content(
                &db,
                &alice,
                &meta,
                &library.id,
                &AddContentRequest {
                    node_kind: "file".to_string(),
                    node_id: "pub-file".to_string(),
                    section_id: None,
                },
            )
            .await
            .expect("add content");
        }
        // Anonymous + non-member see only the public library (B-06);
        // the owner sees both; a private node is NotFound to others.
        let anon_page = node_libraries(&db, &anon, "file", "pub-file", None, 50)
            .await
            .expect("anon node libraries");
        assert_eq!(anon_page.items.len(), 1);
        assert_eq!(anon_page.items[0].id, public_lib.id);
        let bob_page = node_libraries(&db, &bob, "file", "pub-file", None, 50)
            .await
            .expect("bob node libraries");
        assert_eq!(bob_page.items.len(), 1);
        let alice_page = node_libraries(&db, &alice, "file", "pub-file", None, 50)
            .await
            .expect("alice node libraries");
        assert_eq!(alice_page.items.len(), 2);
        assert!(
            node_libraries(&db, &bob, "file", "priv-file", None, 50)
                .await
                .is_err()
        );

        // Cursor walk over libraries: no duplicates or skips (B-08).
        for index in 0..5 {
            create_library(
                &db,
                &alice,
                &meta,
                &create_req(&format!("Walk Lib {index}")),
            )
            .await
            .expect("walk lib");
        }
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = list_libraries_page(&db, &alice, None, false, cursor.as_deref(), 3)
                .await
                .expect("libraries page");
            seen.extend(page.items.iter().map(|library| library.id.clone()));
            cursor = page.next_page_token;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(seen.len(), 7);
        let mut deduped = seen.clone();
        deduped.sort();
        deduped.dedup();
        assert_eq!(deduped.len(), seen.len());
    }
}
