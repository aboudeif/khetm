//! Posts, post comments & reactions (Khetm Stage 2; master plan
//! §7.1, §7.2).
//!
//! A post is one independent entity — standalone, or associated
//! with a file, folder or library — never duplicated because it
//! appears in several feeds (Stage 3 distributes the same row).
//! Comments belong to posts (one reply level, mirroring the
//! inherited file comments); reactions are one per user per target.
//!
//! Visibility (unresolved decision #8, documented default):
//! standalone posts are visible to every authenticated caller; a
//! post associated with content follows that content's visibility —
//! file/folder posts need Read on the node through the permission
//! engine, library posts need library visibility. The author and
//! admins always see their posts. Invisible posts answer `NotFound`
//! everywhere, including comment and reaction endpoints, and
//! attachments the caller cannot read are omitted from views.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, Capability, SharingMode};
use crate::types::{Cursor, Id, Page};

use super::feed::{ActivityType, NewActivity};
use super::{Actor, RequestMeta};

/// Maximum post/comment body length, in characters.
pub const POST_BODY_MAX_CHARS: usize = 5000;
/// Maximum file attachments per post.
pub const POST_ATTACHMENTS_MAX: usize = 10;
/// Candidate rows scanned per visibility batch in post listing.
pub const POST_SCAN_BATCH: i64 = 200;
/// The reaction catalog (plan §7.2: determined during
/// implementation).
pub const REACTION_KINDS: [&str; 3] = ["like", "love", "insightful"];

/// Reaction totals for one kind.
#[derive(Debug, Clone, Serialize)]
pub struct ReactionCount {
    pub kind: String,
    pub count: i64,
}

/// One file attachment on a post (only ones the caller can read).
/// Enriched metadata (B-07) so cards render meaningful previews
/// without extra requests; `page_count` is `None` when extraction
/// has not determined it — never fabricated.
#[derive(Debug, Clone, Serialize)]
pub struct AttachmentView {
    pub file_id: String,
    pub name: String,
    pub sharing_mode: SharingMode,
    pub owner_id: String,
    pub mime_type: Option<String>,
    pub category: String,
    pub size_bytes: Option<i64>,
    pub thumbnail_url: Option<String>,
    pub thumbnail_status: String,
    pub page_count: Option<i64>,
}

/// SQL fragment + row shape shared by every AttachmentView loader.
/// Columns: file_id, name, sharing_mode, owner_id, mime, category,
/// size, thumbnail_status, has_artwork, page_count.
pub(crate) const ATTACHMENT_COLUMNS: &str = "f.id, f.name, f.sharing_mode, f.owner_id, \
    COALESCE(f.detected_mime, f.extension_mime), f.category, v.size_bytes, \
    f.thumbnail_status, f.has_artwork, f.page_count";

#[allow(clippy::too_many_arguments)]
pub(crate) fn attachment_view(
    file_id: String,
    name: String,
    mode: &str,
    owner_id: String,
    mime_type: Option<String>,
    category: String,
    size_bytes: Option<i64>,
    thumbnail_status: String,
    has_artwork: i64,
    page_count: Option<i64>,
) -> AppResult<AttachmentView> {
    let thumbnail_url = if category == "image"
        || ((category == "audio" || category == "video") && has_artwork != 0)
    {
        Some(format!(
            "files/{file_id}/thumbnail?size={}",
            crate::config::THUMBNAIL_GRID_PX
        ))
    } else {
        None
    };
    Ok(AttachmentView {
        file_id,
        name,
        sharing_mode: SharingMode::from_db_value(mode)?,
        owner_id,
        mime_type: mime_type.map(|m| {
            if m.eq_ignore_ascii_case("audio/m4a") {
                "audio/mp4".to_string()
            } else {
                m
            }
        }),
        category,
        size_bytes,
        thumbnail_url,
        thumbnail_status,
        page_count,
    })
}

/// One post, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct PostView {
    pub id: String,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub body: String,
    /// `file` | `folder` | `library` | null (standalone).
    pub node_kind: Option<String>,
    pub node_id: Option<String>,
    pub attachments: Vec<AttachmentView>,
    pub comment_count: i64,
    pub reactions: Vec<ReactionCount>,
    pub my_reaction: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One comment on a post.
#[derive(Debug, Clone, Serialize)]
pub struct PostCommentView {
    pub id: String,
    pub post_id: String,
    pub parent_comment_id: Option<String>,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub body: String,
    pub edited_at: Option<i64>,
    pub reactions: Vec<ReactionCount>,
    pub my_reaction: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Create-post request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreatePostRequest {
    pub body: String,
    /// `file` | `folder` | `library`; absent = standalone.
    pub node_kind: Option<String>,
    pub node_id: Option<String>,
    /// File ids to attach (owned by the author, or public).
    #[serde(default)]
    pub attachment_file_ids: Vec<String>,
}

/// Update-post / update-comment request body.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateBodyRequest {
    pub body: String,
}

/// Create-comment request body.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateCommentRequest {
    pub body: String,
    /// Top-level comment to reply to; absent = top-level.
    pub parent_comment_id: Option<String>,
}

/// Set-reaction request body.
#[derive(Debug, Clone, Deserialize)]
pub struct SetReactionRequest {
    pub kind: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct PostRow {
    id: String,
    author_id: String,
    body: String,
    node_kind: Option<String>,
    node_id: Option<String>,
    created_at: i64,
    updated_at: i64,
    deleted_at: Option<i64>,
}

fn post_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    target_type: &str,
    target_id: &str,
    post: Option<&PostRow>,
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
        file_id: post.and_then(|post| match post.node_kind.as_deref() {
            Some("file") => post.node_id.clone(),
            _ => None,
        }),
        outcome: Outcome::Success,
        file_name_snapshot: None,
        file_path_snapshot: None,
        version_id: None,
        details,
        correlation_id: meta.correlation_id.clone(),
    }
}

fn validate_body(body: &str) -> AppResult<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed.chars().count() > POST_BODY_MAX_CHARS {
        return Err(AppError::validation_failed("post.invalid_body"));
    }
    Ok(trimmed.to_string())
}

async fn load_post(db: &Db, post_id: &str) -> AppResult<Option<PostRow>> {
    let row: Option<PostRow> = sqlx::query_as(
        "SELECT id, author_id, body, node_kind, node_id, created_at, updated_at, deleted_at \
         FROM posts WHERE id = ?",
    )
    .bind(post_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row)
}

/// Whether the caller may see this post (see module docs).
pub(crate) async fn can_view_post(db: &Db, actor: &Actor, post: &PostRow) -> AppResult<bool> {
    if post.deleted_at.is_some() {
        return Ok(false);
    }
    if actor.is_admin || post.author_id == actor.user_id {
        return Ok(true);
    }
    match (post.node_kind.as_deref(), post.node_id.as_deref()) {
        (None, _) => Ok(true),
        (Some("library"), Some(library_id)) => {
            Ok(super::libraries::get_library(db, actor, library_id)
                .await
                .is_ok())
        }
        (Some(kind), Some(node_id)) => {
            permissions::can(db, Some(actor), kind, node_id, Capability::Read).await
        }
        _ => Ok(false),
    }
}

async fn require_viewable_post(db: &Db, actor: &Actor, post_id: &str) -> AppResult<PostRow> {
    let post = load_post(db, post_id).await?.ok_or(AppError::NotFound)?;
    if !can_view_post(db, actor, &post).await? {
        return Err(AppError::NotFound);
    }
    Ok(post)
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

async fn author_identity(db: &Db, author_id: &str) -> AppResult<(String, Option<String>)> {
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT display_name, avatar_blob_hash FROM users WHERE id = ?")
            .bind(author_id)
            .fetch_optional(db.pool())
            .await?;
    Ok(match row {
        Some((name, hash)) => (name, super::avatar_url(author_id, hash.as_deref())),
        None => (String::new(), None),
    })
}

async fn to_post_view(db: &Db, actor: &Actor, post: PostRow) -> AppResult<PostView> {
    let (author_name, author_avatar_url) = author_identity(db, &post.author_id).await?;
    let sql = format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM post_attachments a \
         JOIN files f ON f.id = a.file_id \
         LEFT JOIN versions v ON v.id = f.current_version_id \
         WHERE a.post_id = ? AND f.is_deleted = 0 AND f.is_blocked = 0 \
         ORDER BY a.position ASC, a.file_id ASC"
    );
    #[allow(clippy::type_complexity)]
    let attachment_rows: Vec<(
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
        .bind(&post.id)
        .fetch_all(db.pool())
        .await?;
    let mut attachments = Vec::new();
    for (file_id, name, mode, owner_id, mime, category, size, thumb_status, artwork, pages) in
        attachment_rows
    {
        if permissions::can(db, Some(actor), "file", &file_id, Capability::Read).await? {
            attachments.push(attachment_view(
                file_id,
                name,
                &mode,
                owner_id,
                mime,
                category,
                size,
                thumb_status,
                artwork,
                pages,
            )?);
        }
    }
    let comment_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM post_comments WHERE post_id = ? AND deleted_at IS NULL",
    )
    .bind(&post.id)
    .fetch_one(db.pool())
    .await?;
    Ok(PostView {
        reactions: reaction_counts(db, "post", &post.id).await?,
        my_reaction: my_reaction(db, actor, "post", &post.id).await?,
        id: post.id,
        author_id: post.author_id,
        author_name,
        author_avatar_url,
        body: post.body,
        node_kind: post.node_kind,
        node_id: post.node_id,
        attachments,
        comment_count,
        created_at: post.created_at,
        updated_at: post.updated_at,
    })
}

/// Validate an attachment file: exists, live, not blocked, and
/// either owned by the author or Public (attaching someone else's
/// Selected file would expose it beyond its sharing).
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

/// One attachable file (B-11): the enriched attachment shape plus
/// whether the caller owns it.
#[derive(Debug, Clone, Serialize)]
pub struct AttachableFile {
    #[serde(flatten)]
    pub attachment: AttachmentView,
    pub is_own: bool,
    pub created_at: i64,
}

/// Search files the caller may attach to a post/contribution
/// (B-11): their own live files plus other users' Public live
/// files — exactly the set [`validate_attachment`] accepts, so
/// discovery never offers a file creation would reject. Blocked
/// and trashed files are excluded; name substring filter;
/// cursor-paginated, newest first.
pub async fn list_attachable_files(
    db: &Db,
    actor: &Actor,
    query: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<AttachableFile>> {
    actor.require_authenticated()?;
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let pattern = format!("%{}%", query.unwrap_or("").trim());
    let mut qb = sqlx::QueryBuilder::new(format!(
        "SELECT {ATTACHMENT_COLUMNS}, f.created_at FROM files f \
         LEFT JOIN versions v ON v.id = f.current_version_id \
         WHERE f.is_deleted = 0 AND f.is_blocked = 0 \
           AND (f.owner_id = "
    ));
    qb.push_bind(actor.user_id.clone());
    qb.push(" OR f.sharing_mode = 'public' OR ");
    qb.push_bind(i64::from(actor.is_admin));
    qb.push(" = 1) AND f.name LIKE ");
    qb.push_bind(pattern);
    if let Some(cursor) = &cursor {
        qb.push(" AND (f.created_at < ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" OR (f.created_at = ");
        qb.push_bind(cursor.created_at_ms);
        qb.push(" AND f.id < ");
        qb.push_bind(cursor.id.clone());
        qb.push("))");
    }
    qb.push(" ORDER BY f.created_at DESC, f.id DESC LIMIT ");
    qb.push_bind(page_size as i64 + 1);
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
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
        i64,
    )> = qb.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.10, row.0.clone()));
    let mut items = Vec::new();
    for (fid, name, mode, owner, mime, cat, size, status, artwork, pages, created_at) in page.items
    {
        let is_own = owner == actor.user_id;
        items.push(AttachableFile {
            attachment: attachment_view(
                fid, name, &mode, owner, mime, cat, size, status, artwork, pages,
            )?,
            is_own,
            created_at,
        });
    }
    Ok(Page {
        items,
        next_page_token: page.next_page_token,
    })
}

/// Publish a post, standalone or associated with content the author
/// can read/see.
pub async fn create_post(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    req: &CreatePostRequest,
) -> AppResult<PostView> {
    let body = validate_body(&req.body)?;
    let (node_kind, node_id) = match (&req.node_kind, &req.node_id) {
        (None, None) => (None, None),
        (Some(kind), Some(id)) => {
            match kind.as_str() {
                "file" | "folder" => {
                    if !permissions::can(db, Some(actor), kind, id, Capability::Read).await? {
                        return Err(AppError::NotFound);
                    }
                }
                "library" => {
                    super::libraries::get_library(db, actor, id).await?;
                }
                _ => return Err(AppError::validation_failed("post.invalid_node_kind")),
            }
            (Some(kind.clone()), Some(id.clone()))
        }
        _ => return Err(AppError::validation_failed("post.invalid_node")),
    };
    if req.attachment_file_ids.len() > POST_ATTACHMENTS_MAX {
        return Err(AppError::validation_failed("post.too_many_attachments"));
    }
    for file_id in &req.attachment_file_ids {
        validate_attachment(db, actor, file_id).await?;
    }
    let now = now_epoch_ms();
    let post = PostRow {
        id: Id::new().to_string(),
        author_id: actor.user_id.clone(),
        body,
        node_kind,
        node_id,
        created_at: now,
        updated_at: now,
        deleted_at: None,
    };
    let event = post_event(
        actor,
        meta,
        "post.created",
        "post",
        &post.id,
        Some(&post),
        json!({ "node_kind": post.node_kind, "node_id": post.node_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO posts (id, author_id, body, node_kind, node_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&post.id)
    .bind(&post.author_id)
    .bind(&post.body)
    .bind(&post.node_kind)
    .bind(&post.node_id)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    for (position, file_id) in req.attachment_file_ids.iter().enumerate() {
        sqlx::query(
            "INSERT OR IGNORE INTO post_attachments (post_id, file_id, position) \
             VALUES (?, ?, ?)",
        )
        .bind(&post.id)
        .bind(file_id)
        .bind(i64::try_from(position).unwrap_or(i64::MAX))
        .execute(&mut *tx)
        .await?;
    }
    audit_record(&mut tx, &event).await?;
    // Stage 3: one social activity for the post, in the same
    // transaction; walls distribute this single row.
    let mut activity =
        NewActivity::new(&actor.user_id, ActivityType::PostCreated).target("post", &post.id);
    activity = match (post.node_kind.as_deref(), post.node_id.as_deref()) {
        (Some("library"), Some(library_id)) => activity.library(library_id),
        (Some(kind), Some(node_id)) => activity.node(kind, node_id),
        _ => activity,
    };
    super::feed::record(&mut tx, &activity).await?;
    tx.commit().await?;
    to_post_view(db, actor, post).await
}

/// Fetch one viewable post.
pub async fn get_post(db: &Db, actor: &Actor, post_id: &str) -> AppResult<PostView> {
    let post = require_viewable_post(db, actor, post_id).await?;
    to_post_view(db, actor, post).await
}

/// List posts, newest first, filtered by author and/or associated
/// node, keeping only posts the caller can see. Visibility is
/// evaluated per post after an overfetch, so a page may return
/// fewer than `limit` when restricted posts are filtered out.
pub async fn list_posts(
    db: &Db,
    actor: &Actor,
    author_id: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    limit: i64,
) -> AppResult<Vec<PostView>> {
    Ok(
        list_posts_page(db, actor, author_id, node_kind, node_id, None, limit)
            .await?
            .items,
    )
}

/// Cursor-paginated post list (B-08), newest first. Related-post
/// semantics (B-10): filtering by a file node matches posts
/// associated with it AND posts that merely attach it. Candidates
/// are scanned in batches and visibility-filtered, so a page is
/// filled whenever enough visible posts exist; the cursor resumes
/// after the last scanned row (no duplicates, no skips).
pub async fn list_posts_page(
    db: &Db,
    actor: &Actor,
    author_id: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<PostView>> {
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let mut scan: Option<Cursor> = match cursor {
        Some(token) => Some(Cursor::decode(token)?),
        None => None,
    };
    let mut items: Vec<PostView> = Vec::new();
    let mut exhausted = false;
    // Bounded scan: at most this many candidate batches per page.
    const SCAN_BATCHES_MAX: usize = 20;
    for _ in 0..SCAN_BATCHES_MAX {
        if items.len() >= page_size {
            break;
        }
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, author_id, body, node_kind, node_id, created_at, updated_at, deleted_at \
             FROM posts WHERE deleted_at IS NULL",
        );
        if let Some(author) = author_id {
            query.push(" AND author_id = ");
            query.push_bind(author.to_string());
        }
        if let (Some(kind), Some(id)) = (node_kind, node_id) {
            if kind == "file" {
                // Associated OR attachment-associated (B-10).
                query.push(" AND ((node_kind = 'file' AND node_id = ");
                query.push_bind(id.to_string());
                query.push(
                    ") OR EXISTS(SELECT 1 FROM post_attachments pa \
                     WHERE pa.post_id = posts.id AND pa.file_id = ",
                );
                query.push_bind(id.to_string());
                query.push("))");
            } else {
                query.push(" AND node_kind = ");
                query.push_bind(kind.to_string());
                query.push(" AND node_id = ");
                query.push_bind(id.to_string());
            }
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
        query.push_bind(POST_SCAN_BATCH + 1);
        let rows: Vec<PostRow> = query.build_query_as().fetch_all(db.pool()).await?;
        if rows.is_empty() {
            exhausted = true;
            break;
        }
        let batch_len = rows.len();
        for post in rows {
            scan = Some(Cursor {
                created_at_ms: post.created_at,
                id: post.id.clone(),
            });
            if items.len() >= page_size {
                // Cursor must resume at the first unreturned row:
                // step back by re-scanning from the last returned
                // item instead. Handled below via items.last().
                break;
            }
            if can_view_post(db, actor, &post).await? {
                items.push(to_post_view(db, actor, post).await?);
            }
        }
        if batch_len <= POST_SCAN_BATCH as usize {
            // Last candidate batch; exhausted only if we consumed
            // it without filling the page from a full batch.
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
        // Scan budget spent before filling the page: resume after
        // the last scanned candidate.
        scan.map(|cursor| cursor.encode())
    };
    Ok(Page {
        items,
        next_page_token,
    })
}

/// Edit a post's body. Author or admin only.
pub async fn update_post(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    post_id: &str,
    req: &UpdateBodyRequest,
) -> AppResult<PostView> {
    let mut post = require_viewable_post(db, actor, post_id).await?;
    if post.author_id != actor.user_id && !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    post.body = validate_body(&req.body)?;
    post.updated_at = now_epoch_ms();
    let event = post_event(
        actor,
        meta,
        "post.updated",
        "post",
        &post.id,
        Some(&post),
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE posts SET body = ?, updated_at = ? WHERE id = ?")
        .bind(&post.body)
        .bind(post.updated_at)
        .bind(&post.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    to_post_view(db, actor, post).await
}

/// Delete a post (soft). Author or admin only. Comments and
/// reactions stay in the database but become unreachable.
pub async fn delete_post(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    post_id: &str,
) -> AppResult<()> {
    let post = require_viewable_post(db, actor, post_id).await?;
    if post.author_id != actor.user_id && !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    let event = post_event(
        actor,
        meta,
        "post.deleted",
        "post",
        &post.id,
        Some(&post),
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE posts SET deleted_at = ?, updated_at = ? WHERE id = ?")
        .bind(now_epoch_ms())
        .bind(now_epoch_ms())
        .bind(&post.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct CommentRow {
    id: String,
    post_id: String,
    parent_comment_id: Option<String>,
    author_id: String,
    body: String,
    edited_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

async fn to_comment_view(
    db: &Db,
    actor: &Actor,
    comment: CommentRow,
) -> AppResult<PostCommentView> {
    let (author_name, author_avatar_url) = author_identity(db, &comment.author_id).await?;
    Ok(PostCommentView {
        reactions: reaction_counts(db, "post_comment", &comment.id).await?,
        my_reaction: my_reaction(db, actor, "post_comment", &comment.id).await?,
        id: comment.id,
        post_id: comment.post_id,
        parent_comment_id: comment.parent_comment_id,
        author_id: comment.author_id,
        author_name,
        author_avatar_url,
        body: comment.body,
        edited_at: comment.edited_at,
        created_at: comment.created_at,
        updated_at: comment.updated_at,
    })
}

/// Comment on a viewable post, or reply to a top-level comment
/// (one reply level, like the inherited file comments).
pub async fn create_comment(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    post_id: &str,
    req: &CreateCommentRequest,
) -> AppResult<PostCommentView> {
    actor.require_authenticated()?;
    let post = require_viewable_post(db, actor, post_id).await?;
    // Comment capability on the associated content (B-03): an
    // explicit Comment Deny blocks commenting even for readers.
    if let (Some(kind), Some(id)) = (&post.node_kind, &post.node_id) {
        super::require_associated_capability(db, actor, kind, id, Capability::Comment).await?;
    }
    // User blocking (Stage 4): no commenting across a block.
    if super::trust::is_blocked_pair(db, &actor.user_id, &post.author_id).await? {
        return Err(AppError::Forbidden);
    }
    let body = validate_body(&req.body)?;
    let mut reply_to_author: Option<String> = None;
    if let Some(parent_id) = &req.parent_comment_id {
        let parent: Option<(String, Option<String>, String)> = sqlx::query_as(
            "SELECT post_id, parent_comment_id, author_id FROM post_comments \
             WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(parent_id)
        .fetch_optional(db.pool())
        .await?;
        let (parent_post_id, grandparent, parent_author) = parent.ok_or(AppError::NotFound)?;
        reply_to_author = Some(parent_author);
        if parent_post_id != post.id {
            return Err(AppError::NotFound);
        }
        if grandparent.is_some() {
            return Err(AppError::validation_failed("post.reply_depth"));
        }
    }
    let now = now_epoch_ms();
    let comment = CommentRow {
        id: Id::new().to_string(),
        post_id: post.id.clone(),
        parent_comment_id: req.parent_comment_id.clone(),
        author_id: actor.user_id.clone(),
        body,
        edited_at: None,
        created_at: now,
        updated_at: now,
    };
    let event = post_event(
        actor,
        meta,
        "post_comment.created",
        "post_comment",
        &comment.id,
        Some(&post),
        json!({ "post_id": post.id, "parent_comment_id": req.parent_comment_id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO post_comments \
         (id, post_id, parent_comment_id, author_id, body, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&comment.id)
    .bind(&comment.post_id)
    .bind(&comment.parent_comment_id)
    .bind(&comment.author_id)
    .bind(&comment.body)
    .bind(now)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    // Social notifications (B-09): post author, plus the parent
    // comment author on replies.
    super::notifications::notify_social(
        &mut tx,
        &post.author_id,
        &actor.user_id,
        super::notifications::NotificationKind::PostComment,
        "post",
        &post.id,
    )
    .await?;
    if let Some(parent_author) = &reply_to_author {
        super::notifications::notify_social(
            &mut tx,
            parent_author,
            &actor.user_id,
            super::notifications::NotificationKind::PostComment,
            "post",
            &post.id,
        )
        .await?;
    }
    tx.commit().await?;
    to_comment_view(db, actor, comment).await
}

/// List a viewable post's comments, oldest first, replies inline
/// with their `parent_comment_id` set. Deleted comments are omitted.
pub async fn list_comments(
    db: &Db,
    actor: &Actor,
    post_id: &str,
    limit: i64,
) -> AppResult<Vec<PostCommentView>> {
    Ok(list_comments_page(db, actor, post_id, None, limit)
        .await?
        .items)
}

/// Cursor-paginated post comments (B-08), oldest first; cursor
/// resumes strictly after `(created_at, id)`.
pub async fn list_comments_page(
    db: &Db,
    actor: &Actor,
    post_id: &str,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<Page<PostCommentView>> {
    let post = require_viewable_post(db, actor, post_id).await?;
    let page_size =
        crate::types::clamp_page_size(Some(limit), i64::from(crate::config::PAGE_SIZE_DEFAULT));
    let cursor = cursor.map(Cursor::decode).transpose()?;
    let mut query = sqlx::QueryBuilder::new(
        "SELECT id, post_id, parent_comment_id, author_id, body, edited_at, \
         created_at, updated_at FROM post_comments \
         WHERE post_id = ",
    );
    query.push_bind(post.id.clone());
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
    let rows: Vec<CommentRow> = query.build_query_as().fetch_all(db.pool()).await?;
    let page = crate::types::cursor_page(rows, page_size, |row| (row.created_at, row.id.clone()));
    let mut items = Vec::with_capacity(page.items.len());
    for comment in page.items {
        items.push(to_comment_view(db, actor, comment).await?);
    }
    Ok(Page {
        items,
        next_page_token: page.next_page_token,
    })
}

async fn load_comment(db: &Db, comment_id: &str) -> AppResult<Option<CommentRow>> {
    let row: Option<CommentRow> = sqlx::query_as(
        "SELECT id, post_id, parent_comment_id, author_id, body, edited_at, \
         created_at, updated_at FROM post_comments \
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(comment_id)
    .fetch_optional(db.pool())
    .await?;
    Ok(row)
}

/// Edit a comment. Author or admin only.
pub async fn update_comment(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    comment_id: &str,
    req: &UpdateBodyRequest,
) -> AppResult<PostCommentView> {
    let mut comment = load_comment(db, comment_id)
        .await?
        .ok_or(AppError::NotFound)?;
    let post = require_viewable_post(db, actor, &comment.post_id).await?;
    if comment.author_id != actor.user_id && !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    comment.body = validate_body(&req.body)?;
    let now = now_epoch_ms();
    comment.edited_at = Some(now);
    comment.updated_at = now;
    let event = post_event(
        actor,
        meta,
        "post_comment.edited",
        "post_comment",
        &comment.id,
        Some(&post),
        json!({ "post_id": post.id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE post_comments SET body = ?, edited_at = ?, updated_at = ? WHERE id = ?")
        .bind(&comment.body)
        .bind(now)
        .bind(now)
        .bind(&comment.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    to_comment_view(db, actor, comment).await
}

/// Delete a comment (soft). Author or admin only.
pub async fn delete_comment(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    comment_id: &str,
) -> AppResult<()> {
    let comment = load_comment(db, comment_id)
        .await?
        .ok_or(AppError::NotFound)?;
    let post = require_viewable_post(db, actor, &comment.post_id).await?;
    if comment.author_id != actor.user_id && !actor.is_admin {
        return Err(AppError::Forbidden);
    }
    let event = post_event(
        actor,
        meta,
        "post_comment.deleted",
        "post_comment",
        &comment.id,
        Some(&post),
        json!({ "post_id": post.id }),
    );
    let mut tx = db.pool().begin().await?;
    sqlx::query("UPDATE post_comments SET deleted_at = ?, updated_at = ? WHERE id = ?")
        .bind(now_epoch_ms())
        .bind(now_epoch_ms())
        .bind(&comment.id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

fn validate_reaction_target(kind: &str) -> AppResult<&str> {
    match kind {
        "post" | "post_comment" | "debate" | "debate_argument" => Ok(kind),
        _ => Err(AppError::validation_failed("reaction.invalid_target_kind")),
    }
}

/// Resolve a reaction target, enforcing visibility, and return
/// the associated file id for the audit event (when any). Debate
/// targets (Stage 4) resolve through the debates service, whose
/// visibility follows the debated content.
async fn require_reaction_target(
    db: &Db,
    actor: &Actor,
    target_kind: &str,
    target_id: &str,
    enforce_block: bool,
) -> AppResult<(String, Option<String>)> {
    let node_file = |kind: &Option<String>, id: &Option<String>| match (kind.as_deref(), id) {
        (Some("file"), Some(id)) => Some(id.clone()),
        _ => None,
    };
    // User blocking (Stage 4): no reacting across a block with the
    // target's author/creator, matching comment/follow guards.
    let (author_id, file_id) = match target_kind {
        "post" => {
            let post = require_viewable_post(db, actor, target_id).await?;
            let file_id = node_file(&post.node_kind, &post.node_id);
            (post.author_id, file_id)
        }
        "post_comment" => {
            let comment = load_comment(db, target_id)
                .await?
                .ok_or(AppError::NotFound)?;
            let post = require_viewable_post(db, actor, &comment.post_id).await?;
            let file_id = node_file(&post.node_kind, &post.node_id);
            (comment.author_id, file_id)
        }
        "debate" => {
            let debate = super::debates::require_viewable_debate(db, actor, target_id).await?;
            let file_id = node_file(&Some(debate.node_kind), &Some(debate.node_id));
            (debate.creator_id, file_id)
        }
        _ => {
            let debate = super::debates::require_argument_debate(db, actor, target_id).await?;
            let file_id = node_file(&Some(debate.node_kind), &Some(debate.node_id));
            (debate.creator_id, file_id)
        }
    };
    if enforce_block && super::trust::is_blocked_pair(db, &actor.user_id, &author_id).await? {
        return Err(AppError::Forbidden);
    }
    Ok((author_id, file_id))
}

/// Audit event for a reaction change on any target kind.
fn reaction_event(
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    target_kind: &str,
    target_id: &str,
    file_id: Option<String>,
    details: serde_json::Value,
) -> ActivityEvent {
    ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some(target_kind.to_string()),
        target_id: Some(target_id.to_string()),
        file_id,
        outcome: Outcome::Success,
        file_name_snapshot: None,
        file_path_snapshot: None,
        version_id: None,
        details,
        correlation_id: meta.correlation_id.clone(),
    }
}

/// Set (or replace) the caller's reaction on a post or comment.
pub async fn set_reaction(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    target_kind: &str,
    target_id: &str,
    req: &SetReactionRequest,
) -> AppResult<Vec<ReactionCount>> {
    let target_kind = validate_reaction_target(target_kind)?;
    if !REACTION_KINDS.contains(&req.kind.as_str()) {
        return Err(AppError::validation_failed("reaction.invalid_kind"));
    }
    actor.require_authenticated()?;
    let (target_author, file_id) =
        require_reaction_target(db, actor, target_kind, target_id, true).await?;
    let event = reaction_event(
        actor,
        meta,
        "reaction.added",
        target_kind,
        target_id,
        file_id,
        json!({ "kind": req.kind }),
    );
    let mut tx = db.pool().begin().await?;
    let previous: Option<String> = sqlx::query_scalar(
        "SELECT kind FROM reactions WHERE target_kind = ? AND target_id = ? AND user_id = ?",
    )
    .bind(target_kind)
    .bind(target_id)
    .bind(&actor.user_id)
    .fetch_optional(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO reactions (target_kind, target_id, user_id, kind, created_at) \
         VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(target_kind, target_id, user_id) \
         DO UPDATE SET kind = excluded.kind",
    )
    .bind(target_kind)
    .bind(target_id)
    .bind(&actor.user_id)
    .bind(&req.kind)
    .bind(now_epoch_ms())
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    if previous.as_deref() != Some(req.kind.as_str()) {
        // Notify the target author (B-09); navigation resolves to
        // the post/debate containing the target.
        let (nav_kind, nav_id) = match target_kind {
            "post" => ("post", target_id.to_string()),
            "post_comment" => {
                let post_id: Option<String> =
                    sqlx::query_scalar("SELECT post_id FROM post_comments WHERE id = ?")
                        .bind(target_id)
                        .fetch_optional(&mut *tx)
                        .await?;
                ("post", post_id.unwrap_or_else(|| target_id.to_string()))
            }
            "debate" => ("debate", target_id.to_string()),
            _ => {
                let debate_id: Option<String> =
                    sqlx::query_scalar("SELECT debate_id FROM debate_arguments WHERE id = ?")
                        .bind(target_id)
                        .fetch_optional(&mut *tx)
                        .await?;
                ("debate", debate_id.unwrap_or_else(|| target_id.to_string()))
            }
        };
        super::notifications::notify_social(
            &mut tx,
            &target_author,
            &actor.user_id,
            super::notifications::NotificationKind::PostReaction,
            nav_kind,
            &nav_id,
        )
        .await?;
    }
    tx.commit().await?;
    reaction_counts(db, target_kind, target_id).await
}

/// Remove the caller's reaction from a post or comment. Idempotent.
pub async fn remove_reaction(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    target_kind: &str,
    target_id: &str,
) -> AppResult<Vec<ReactionCount>> {
    let target_kind = validate_reaction_target(target_kind)?;
    // Removing one's own reaction stays allowed across a block.
    let (_author, file_id) =
        require_reaction_target(db, actor, target_kind, target_id, false).await?;
    let event = reaction_event(
        actor,
        meta,
        "reaction.removed",
        target_kind,
        target_id,
        file_id,
        json!({}),
    );
    let mut tx = db.pool().begin().await?;
    let removed = sqlx::query(
        "DELETE FROM reactions \
         WHERE target_kind = ? AND target_id = ? AND user_id = ?",
    )
    .bind(target_kind)
    .bind(target_id)
    .bind(&actor.user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if removed != 0 {
        audit_record(&mut tx, &event).await?;
    }
    tx.commit().await?;
    reaction_counts(db, target_kind, target_id).await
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

    fn post_req(body: &str) -> CreatePostRequest {
        CreatePostRequest {
            body: body.to_string(),
            node_kind: None,
            node_id: None,
            attachment_file_ids: Vec::new(),
        }
    }

    #[tokio::test]
    async fn standalone_post_comments_and_reactions() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        seed_user(&db, "bob").await;
        let alice = Actor::new("alice", false);
        let bob = Actor::new("bob", false);
        let meta = RequestMeta::default();

        let post = create_post(&db, &alice, &meta, &post_req("Hello Khetm"))
            .await
            .expect("create post");
        let comment = create_comment(
            &db,
            &bob,
            &meta,
            &post.id,
            &CreateCommentRequest {
                body: "Welcome".to_string(),
                parent_comment_id: None,
            },
        )
        .await
        .expect("comment");
        let reply = create_comment(
            &db,
            &alice,
            &meta,
            &post.id,
            &CreateCommentRequest {
                body: "Thanks".to_string(),
                parent_comment_id: Some(comment.id.clone()),
            },
        )
        .await
        .expect("reply");
        // One reply level only.
        assert!(
            create_comment(
                &db,
                &bob,
                &meta,
                &post.id,
                &CreateCommentRequest {
                    body: "Too deep".to_string(),
                    parent_comment_id: Some(reply.id.clone()),
                },
            )
            .await
            .is_err()
        );
        let counts = set_reaction(
            &db,
            &bob,
            &meta,
            "post",
            &post.id,
            &SetReactionRequest {
                kind: "like".to_string(),
            },
        )
        .await
        .expect("react");
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].count, 1);
        // Replacing a reaction keeps one per user.
        let counts = set_reaction(
            &db,
            &bob,
            &meta,
            "post",
            &post.id,
            &SetReactionRequest {
                kind: "love".to_string(),
            },
        )
        .await
        .expect("replace reaction");
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[0].kind, "love");
        let view = get_post(&db, &bob, &post.id).await.expect("get post");
        assert_eq!(view.comment_count, 2);
        assert_eq!(view.my_reaction.as_deref(), Some("love"));
        // Non-author cannot edit or delete.
        assert!(
            update_post(
                &db,
                &bob,
                &meta,
                &post.id,
                &UpdateBodyRequest {
                    body: "Hijack".to_string()
                },
            )
            .await
            .is_err()
        );
        delete_post(&db, &alice, &meta, &post.id)
            .await
            .expect("delete post");
        assert!(get_post(&db, &bob, &post.id).await.is_err());
    }

    #[tokio::test]
    async fn associated_post_follows_content_visibility() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-1", "selected").await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let post = create_post(
            &db,
            &owner,
            &meta,
            &CreatePostRequest {
                body: "About my selected book".to_string(),
                node_kind: Some("file".to_string()),
                node_id: Some("file-1".to_string()),
                attachment_file_ids: vec!["file-1".to_string()],
            },
        )
        .await
        .expect("create associated post");
        // Outsider: post invisible, unlisted, uncommentable.
        assert!(get_post(&db, &outsider, &post.id).await.is_err());
        let listed = list_posts(&db, &outsider, None, None, None, 50)
            .await
            .expect("list");
        assert!(listed.iter().all(|p| p.id != post.id));
        assert!(
            create_comment(
                &db,
                &outsider,
                &meta,
                &post.id,
                &CreateCommentRequest {
                    body: "Sneak".to_string(),
                    parent_comment_id: None,
                },
            )
            .await
            .is_err()
        );
        assert!(
            set_reaction(
                &db,
                &outsider,
                &meta,
                "post",
                &post.id,
                &SetReactionRequest {
                    kind: "like".to_string()
                },
            )
            .await
            .is_err()
        );
        // Making the file public opens the post with it.
        permissions::set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Public)
            .await
            .expect("make public");
        let view = get_post(&db, &outsider, &post.id)
            .await
            .expect("now visible");
        assert_eq!(view.attachments.len(), 1);
    }

    #[tokio::test]
    async fn related_posts_include_attachment_associated_and_anonymous_reads_public() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        seed_user(&db, "bob").await;
        seed_file(&db, "alice", "pub-file", "public").await;
        seed_file(&db, "alice", "priv-file", "private").await;
        let alice = Actor::new("alice", false);
        let bob = Actor::new("bob", false);
        let anon = Actor::anonymous();
        let meta = RequestMeta::default();

        // Standalone post merely attaching the public file (B-10).
        let mut req = post_req("attached only");
        req.attachment_file_ids = vec!["pub-file".to_string()];
        let attached = create_post(&db, &alice, &meta, &req)
            .await
            .expect("attached post");
        assert_eq!(attached.attachments.len(), 1);
        assert_eq!(attached.attachments[0].sharing_mode.as_str(), "public");
        assert!(attached.attachments[0].owner_id == "alice");

        let page = list_posts_page(&db, &anon, None, Some("file"), Some("pub-file"), None, 10)
            .await
            .expect("related page");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].id, attached.id);

        // Anonymous cannot see private-file posts or attach private
        // files of others; attachable discovery lists own + public.
        let mut req = post_req("private attached");
        req.attachment_file_ids = vec!["priv-file".to_string()];
        let private_post = create_post(&db, &alice, &meta, &req)
            .await
            .expect("private attached post");
        // The standalone post itself is public social content, but
        // its private attachment must not leak to non-readers.
        let anon_view = get_post(&db, &anon, &private_post.id)
            .await
            .expect("standalone post is public");
        assert!(anon_view.attachments.is_empty());
        let bob_view = get_post(&db, &bob, &private_post.id)
            .await
            .expect("standalone post is public");
        assert!(bob_view.attachments.is_empty());
        let attachable = list_attachable_files(&db, &bob, None, None, 50)
            .await
            .expect("attachable");
        let ids: Vec<&str> = attachable
            .items
            .iter()
            .map(|item| item.attachment.file_id.as_str())
            .collect();
        assert!(ids.contains(&"pub-file"));
        assert!(!ids.contains(&"priv-file"));
        assert!(
            list_attachable_files(&db, &anon, None, None, 50)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn posts_cursor_walk_has_no_duplicates_or_skips() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        let alice = Actor::new("alice", false);
        let meta = RequestMeta::default();
        let mut created = Vec::new();
        for index in 0..7 {
            let post = create_post(&db, &alice, &meta, &post_req(&format!("post {index}")))
                .await
                .expect("post");
            created.push(post.id);
        }
        let mut seen = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = list_posts_page(&db, &alice, None, None, None, cursor.as_deref(), 3)
                .await
                .expect("page");
            seen.extend(page.items.iter().map(|post| post.id.clone()));
            cursor = page.next_page_token;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(seen.len(), created.len());
        let mut sorted_seen = seen.clone();
        sorted_seen.sort();
        let mut sorted_created = created.clone();
        sorted_created.sort();
        assert_eq!(sorted_seen, sorted_created);
    }
}
