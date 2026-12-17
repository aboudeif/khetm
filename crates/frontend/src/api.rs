//! Typed API client for `/api/v1` (Phase 1 item 1.1; doc 12 §4).
//!
//! One small fetch wrapper over `web-sys`, with `credentials: include`
//! so the first-party session cookie is sent (doc 02 FR-A2). The browser
//! never sees a full API key (doc 02 FR-E4 / NFR-S6): auth is the session
//! cookie, and share-preview calls use the share token in the URL path
//! only, never a secret header.
//!
//! Every JSON response arrives in the `{data, meta}` envelope (doc 10
//! §6.2): paginated bodies unwrap into `data` (items/rows/threads) with
//! the pagination keys in `meta` (`next_page_token`, `page_size`).
//! Errors arrive as `{error: {code, message, details, request_id}}`
//! (doc 10 §6.3); validation failures are HTTP 422 with the field
//! detail in `error.details.detail`. The `request_id` is carried on
//! [`ApiError`] and shown wherever the UI renders an error, so a
//! user-visible failure can be correlated with the server logs.
//!
//! Error handling maps the server's stable error `code` to a locale key
//! (`error.<code>`); raw server messages are never rendered to the user
//! (NFR-C2, NFR-S6). Unknown codes fall back to `error.generic`.
//!
//! Endpoint shapes are the doc 10 §7 contract as implemented under
//! `/api/v1`. Where doc 10 does not define a shape the assumed shape is
//! marked ASSUMED and listed as a NEED in `crates/frontend/README.md`.
//! Every DTO field has a serde default so an extra/missing server field
//! degrades instead of failing the whole parse.
//!
//! Legacy profile handoff (Phase 1 Batches 2–4): the auth endpoints
//! (`/auth/session`, `/auth/login`, `/auth/register`) still return the
//! legacy `UserProfile` with the opaque `settings` blob — only `/me`
//! is typed. [`login`], [`register`] and [`load_session`] therefore
//! fetch `/me` after the auth call and return the typed profile; the
//! blob is never read anywhere in this client (no locale, theme or
//! compression value is ever taken from it).

use std::collections::HashMap;

use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Headers, Request, RequestCredentials, RequestInit, Response};

use crate::constants::{
    API_BASE, CSRF_COOKIE_NAME, CSRF_HEADER_NAME, MILLIS_PER_DAY, PAGE_SIZE_DEFAULT,
    THUMBNAIL_GRID_PX, THUMBNAIL_LIGHTBOX_PX, THUMBNAIL_REFERENCE_PX,
};
use crate::format::date_to_epoch_ms;
use crate::i18n::{Locale, tr, tr_params};
use crate::theme::Theme;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// A failed API call: HTTP status + the server's stable error code.
/// The code (not any message) is what the UI maps to locale text.
/// `request_id` is the server's correlation id for the failed request
/// (`{error.request_id}` / `X-Request-Id`); the UI shows it alongside
/// the error text so a failure can be matched to the server logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    /// HTTP status code (0 = the request never reached the server).
    pub status: u16,
    /// Stable error code, e.g. `unauthorized`, `not_found`, `conflict`.
    pub code: String,
    /// Server correlation id, when the response carried one.
    pub request_id: Option<String>,
}

impl ApiError {
    /// Locale key for the user-facing error text.
    pub fn locale_key(&self) -> String {
        match self.code.as_str() {
            "unauthorized" => "error.unauthorized".to_string(),
            "forbidden" => "error.forbidden".to_string(),
            "not_found" => "error.not_found".to_string(),
            "conflict" => "error.conflict".to_string(),
            "validation_failed" => "error.validation_failed".to_string(),
            "payload_too_large" => "error.payload_too_large".to_string(),
            "storage.quota_exceeded" => "error.storage_quota_exceeded".to_string(),
            "settings.invalid_quota" => "error.invalid_quota".to_string(),
            "settings.quota_not_editable" => "error.quota_not_editable".to_string(),
            "share.unknown_grantee" => "error.unknown_grantee".to_string(),
            "rate_limited" => "error.rate_limited".to_string(),
            "csrf_failed" => "error.csrf_failed".to_string(),
            "offset_mismatch" => "error.offset_mismatch".to_string(),
            "tus.upload_expired" => "error.upload_expired".to_string(),
            "share_password_required" => "error.share_password_required".to_string(),
            "share_expired" => "error.share_expired".to_string(),
            "share_revoked" => "error.share_revoked".to_string(),
            "network_error" => "error.network".to_string(),
            _ => "error.generic".to_string(),
        }
    }

    /// Localised error text for rendering, with the server's request
    /// id appended when one was returned (`error.request_id`). Call
    /// inside a component (it reads the locale from context).
    pub fn message(&self) -> String {
        let base = tr(&self.locale_key());
        match &self.request_id {
            Some(id) => format!("{base} {}", tr_params("error.request_id", &[("id", id)])),
            None => base,
        }
    }

    fn from_status(status: u16) -> Self {
        let code = match status {
            401 => "unauthorized",
            403 => "forbidden",
            404 => "not_found",
            409 => "conflict",
            413 => "payload_too_large",
            422 => "validation_failed",
            429 => "rate_limited",
            _ => "generic",
        };
        Self {
            status,
            code: code.to_string(),
            request_id: None,
        }
    }

    pub(crate) fn network() -> Self {
        Self {
            status: 0,
            code: "network_error".to_string(),
            request_id: None,
        }
    }
}

/// Session context: the signed-in user, or `None` when anonymous.
/// Provided at the app root; pages read it to decide auth redirects and
/// author-only affordances (edit/delete own comments).
pub fn provide_session() -> RwSignal<Option<UserProfile>> {
    let session: RwSignal<Option<UserProfile>> = RwSignal::new(None);
    provide_context(session);
    provide_context(SessionResolved(RwSignal::new(false)));
    session
}

/// Read the session signal from context.
pub fn use_session() -> RwSignal<Option<UserProfile>> {
    expect_context::<RwSignal<Option<UserProfile>>>()
}

/// Whether the initial session probe has finished. Anonymous
/// public browsing (§2.4) must distinguish "not yet known" from
/// "known anonymous" so private routes redirect only after the
/// probe and public routes never flash a sign-in prompt at a
/// signed-in user.
#[derive(Clone, Copy)]
pub struct SessionResolved(pub RwSignal<bool>);

pub fn use_session_resolved() -> RwSignal<bool> {
    expect_context::<SessionResolved>().0
}

/// True when the session probe finished and nobody is signed in.
pub fn is_anonymous() -> bool {
    use_session_resolved().get() && use_session().get().is_none()
}

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

/// Honest per-file compression report (doc 02 FR-C9).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct CompressionInfo {
    /// Original size in bytes.
    pub original_size_bytes: u64,
    /// Compressed (derived) size in bytes, when a compressed copy exists.
    pub compressed_size_bytes: Option<u64>,
    /// Percent saved, when a compressed copy exists.
    pub saving_percent: Option<f64>,
    /// Quality setting that produced the copy, e.g. `JPEG quality 85`.
    pub quality_label: Option<String>,
    /// `lossless`, `visually_lossless` or `already_optimized` (FR-C9).
    pub mode: Option<String>,
    /// Whether EXIF/GPS was stripped on re-encode (FR-C11).
    pub exif_stripped: bool,
}

/// Deserialize a `u64` that the server may send as `null` (a nullable
/// number column): `null` and a missing field both read as `0`.
fn null_as_zero_u64<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<u64>::deserialize(deserializer)?;
    Ok(value.unwrap_or(0))
}

/// The actions the caller may take on a node (Phase 1 item 1.4).
/// All eight flags arrive on every node DTO; a trashed node only
/// allows restore / permanent delete.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct Capabilities {
    pub can_download: bool,
    pub can_rename: bool,
    pub can_move: bool,
    pub can_delete: bool,
    pub can_share: bool,
    pub can_favorite: bool,
    pub can_restore: bool,
    pub can_comment: bool,
    pub can_broadcast: bool,
    pub can_debate: bool,
    pub can_print: bool,
}

/// One file or folder row, as returned by `GET /api/v1/nodes`.
/// The node DTO (Phase 1 item 1.4): `kind` discriminates, `mime_type`
/// is the single canonical MIME type, `thumbnail_url` is the relative
/// thumbnail reference (the API base is prepended here),
/// `is_favorite` is enriched on listings, `capabilities` gates the
/// row actions. The legacy `detected_mime` / `extension_mime` fields
/// are still sent by the server and kept only as a fallback for
/// [`FileItem::mime`] when `mime_type` is absent.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct FileItem {
    pub id: String,
    pub name: String,
    /// `file` or `folder`.
    pub kind: String,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub owner_name: String,
    #[serde(default)]
    pub owner_avatar_url: Option<String>,
    #[serde(default)]
    pub is_following: bool,
    #[serde(default)]
    pub follower_count: i64,
    #[serde(default)]
    pub page_count: Option<i64>,
    pub parent_id: Option<String>,
    pub folder_id: Option<String>,
    pub detected_mime: Option<String>,
    pub extension_mime: Option<String>,
    /// Canonical MIME type (detected, else extension).
    pub mime_type: Option<String>,
    /// `image` | `audio` | `video` | `other` (doc 02 FR-D2).
    pub category: Option<String>,
    pub mime_mismatch: bool,
    /// Size of the current version. The server sends `number|null`
    /// (LEFT JOIN on versions); a null reads as `0` here so a single
    /// version-less row cannot fail the whole list parse.
    #[serde(deserialize_with = "null_as_zero_u64")]
    pub size_bytes: u64,
    /// Current content version. The server sends `number|null`; a null
    /// reads as `0` (see `size_bytes`).
    #[serde(deserialize_with = "null_as_zero_u64")]
    pub current_version: u64,
    /// Metadata version — the `base_version` for PATCH rename/move
    /// (FR-F5). Distinct from `current_version` (content version):
    /// a rename bumps this, never the content version.
    pub version: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_secs: Option<f64>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub title: Option<String>,
    pub track_no: Option<u32>,
    pub date_taken: Option<i64>,
    pub has_gps: bool,
    pub camera: Option<String>,
    pub codec: Option<String>,
    pub has_artwork: bool,
    /// BLAKE3 hash of the current version's blob, when one exists.
    pub checksum: Option<String>,
    /// Hash algorithm of `checksum` (`blake3` when a checksum is set).
    pub checksum_algorithm: Option<String>,
    /// Thumbnail readiness (`pending` | `ready` | `failed` | `none`,
    /// review-fix round item 1): the thumbnails job runs after
    /// promotion, so a fresh image reports `pending` until its
    /// thumbnail exists. `None` (older responses) reads as ready.
    pub thumbnail_status: Option<String>,
    /// Audio genre from the file's tags (`None` when untagged;
    /// review-fix round item 7).
    pub genre: Option<String>,
    /// Content classification label (`None` = the list default,
    /// `Others` for images / `Other` for videos; review-fix round
    /// item 2).
    pub classification: Option<String>,
    /// Relative thumbnail reference (`files/{id}/thumbnail?size=256`),
    /// images only; the API base is prepended by
    /// [`FileItem::thumbnail_url`].
    pub thumbnail_url: Option<String>,
    /// Whether the signed-in user has favorited this file (enriched
    /// on listings; `false` for a plain single-row fetch).
    pub is_favorite: bool,
    /// The actions the caller may take on this node.
    pub capabilities: Capabilities,
    /// Sharing mode (`private` | `selected` | `public`), as the
    /// server reports it. A label only: read/download access is
    /// never inferred from it — `capabilities` and the server's
    /// permission engine decide. Empty on DTOs that predate the
    /// field (rendered as unknown, never as private).
    #[serde(default)]
    pub sharing_mode: String,
    /// Number of live direct children (folders only; `0` for a
    /// single-row fetch, where the count is not computed).
    pub child_count: u64,
    pub is_deleted: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub compression: Option<CompressionInfo>,
    /// Unread comment count for the current user (ASSUMED field; see
    /// NEED N7). Defaults to zero when the server does not send it.
    pub unread_comment_count: u64,
}

impl FileItem {
    pub fn is_folder(&self) -> bool {
        self.kind == "folder"
    }

    /// Whether the file's thumbnail is still being generated
    /// (review-fix round item 1): such an image stays out of the
    /// gallery until the signal flips. `None` (older responses) and
    /// every other status count as not-pending.
    pub fn thumbnail_pending(&self) -> bool {
        self.thumbnail_status.as_deref() == Some("pending")
    }

    /// Whether the thumbnail job failed for this file (review-fix
    /// round item 1): the item renders with a retry affordance
    /// instead of staying hidden forever.
    pub fn thumbnail_failed(&self) -> bool {
        self.thumbnail_status.as_deref() == Some("failed")
    }

    pub fn is_image(&self) -> bool {
        self.category.as_deref() == Some("image")
    }

    pub fn is_audio(&self) -> bool {
        self.category.as_deref() == Some("audio")
    }

    /// Video files (`category == "video"`; doc 02 §1.7 FR-D1, added
    /// for v0.2.0 by Abdullah's 2026-12-09 feedback). The backend
    /// category is added by the parallel backend round (see NEED N11
    /// in `crates/frontend/README.md`); until then no file classifies
    /// as video and the Videos view is empty.
    pub fn is_video(&self) -> bool {
        self.category.as_deref() == Some("video")
    }

    /// Effective MIME type for playback / preview decisions: the
    /// canonical `mime_type` first, the legacy detected/extension
    /// fields only as a fallback.
    pub fn mime(&self) -> String {
        self.mime_type
            .clone()
            .or_else(|| self.detected_mime.clone())
            .or_else(|| self.extension_mime.clone())
            .unwrap_or_default()
    }

    /// Display title for audio tracks (stored tag title, else file name).
    pub fn track_title(&self) -> String {
        self.title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| self.name.clone())
    }

    /// Inline content URL (preview / playback): no `download` flag, so
    /// the response stays inline with no `Content-Disposition` header
    /// (Phase 1 item 1.12). `variant` is `original` (default, FR-F7)
    /// or `compressed` for the derived copy (ASSUMED query param;
    /// NEED N4).
    pub fn content_url(&self, variant: &str) -> String {
        format!(
            "{API_BASE}/files/{}/content?variant={}",
            url_encode(&self.id),
            url_encode(variant)
        )
    }

    /// Save-as download URL: the `/download` alias always answers
    /// `Content-Disposition: attachment` (Phase 1 item 1.12), so a
    /// save-as link never reuses the inline content URL.
    pub fn download_url(&self, variant: &str) -> String {
        format!(
            "{API_BASE}/files/{}/download?variant={}",
            url_encode(&self.id),
            url_encode(variant)
        )
    }

    /// Inline print URL (`GET /files/{id}/print`, Wave 1): served
    /// only when Read and Print both hold; never a download alias.
    pub fn print_url(&self) -> String {
        format!("{API_BASE}/files/{}/print", url_encode(&self.id))
    }

    /// Thumbnail URL at the given pixel size (doc 02 FR-D4). The
    /// server sends the grid-size reference (`thumbnail_url`,
    /// `files/{id}/thumbnail?size=256`) on the DTO itself; it is used
    /// verbatim (API base prepended) only for that reference size
    /// ([`THUMBNAIL_REFERENCE_PX`]), while any other size is built
    /// from the id — the reference only ever carries the reference
    /// size (FL-07: the grid size is 512 px, so grid tiles build
    /// `?size=512` from the id).
    pub fn thumbnail_url(&self, size_px: u32) -> String {
        if size_px == THUMBNAIL_REFERENCE_PX
            && let Some(reference) = &self.thumbnail_url
        {
            return format!("{API_BASE}/{reference}");
        }
        format!(
            "{API_BASE}/files/{}/thumbnail?size={size_px}",
            url_encode(&self.id)
        )
    }

    /// Grid/gallery thumbnail (512 px, FL-07).
    pub fn grid_thumbnail_url(&self) -> String {
        self.thumbnail_url(THUMBNAIL_GRID_PX)
    }

    /// Thumbnail URL for a file id without a DTO (FL-01/QB-1:
    /// activity rows build the thumbnail URL from the event's
    /// `file_id`). The server reference is only a shortcut; the
    /// built URL is identical.
    pub fn thumbnail_url_for(id: &str, size_px: u32) -> String {
        format!(
            "{API_BASE}/files/{}/thumbnail?size={size_px}",
            url_encode(id)
        )
    }

    /// Small thumbnail (256 px) for rendered boxes provably ≤ 256 px
    /// (track thumbs, persistent-player art, music grid covers).
    pub fn small_thumbnail_url(&self) -> String {
        self.thumbnail_url(THUMBNAIL_REFERENCE_PX)
    }

    /// Lightbox image (1280 px) — a separate, larger image than the grid
    /// thumbnail (doc 02 FR-D3).
    pub fn lightbox_url(&self) -> String {
        self.thumbnail_url(THUMBNAIL_LIGHTBOX_PX)
    }
}

/// Cursor-paginated list envelope (doc 02 FR-F8).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ListResponse<T> {
    pub items: Vec<T>,
    pub next_page_token: Option<String>,
}

/// One file version (doc 02 FR-V1).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct FileVersion {
    pub id: String,
    pub version: u64,
    pub size_bytes: u64,
    pub created_at: i64,
    pub created_by: Option<String>,
}

/// Share-link creation request (doc 02 FR-S1/S2).
#[derive(Debug, Clone, Serialize, Default)]
#[serde(default)]
pub struct ShareCreateRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Optional expiry as epoch milliseconds (server `CreateShareRequest`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub hide_download: bool,
}

/// A share link, as returned by creation and by the file's link list.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ShareLink {
    pub id: String,
    pub token: String,
    pub file_id: Option<String>,
    pub folder_id: Option<String>,
    pub role: String,
    pub has_password: bool,
    pub expires_at: Option<i64>,
    pub download_limit: Option<u32>,
    pub download_count: u64,
    pub hide_download: bool,
    pub label: Option<String>,
    pub created_at: i64,
}

impl ShareLink {
    /// Public URL of the share page, relative to the same origin.
    pub fn public_url(&self) -> String {
        format!("/s/{}", url_encode(&self.token))
    }
}

/// One of the caller's own share links (`GET /api/v1/shares`, Phase 1
/// item 1.8): the share's fields with the token included, plus the
/// shared item's name and kind. `item_name` is `None` when the shared
/// file or folder has been permanently deleted since the link was
/// created. The Manage-links surface that lists these is Phase 4
/// (doc 09); the typed client exists so the endpoint is adopted, and
/// the e2e suite covers it through the API.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
#[allow(dead_code)]
pub struct OwnShareLink {
    pub id: String,
    pub token: String,
    pub file_id: Option<String>,
    pub folder_id: Option<String>,
    pub item_name: Option<String>,
    pub item_kind: String,
    pub role: String,
    pub has_password: bool,
    pub expires_at: Option<i64>,
    pub download_limit: Option<u32>,
    pub download_count: u64,
    pub hide_download: bool,
    pub label: Option<String>,
    pub created_at: i64,
}

impl OwnShareLink {
    /// Public URL of the share page, relative to the same origin.
    /// Unused until the Phase 4 Manage-links surface lists these.
    #[allow(dead_code)]
    pub fn public_url(&self) -> String {
        format!("/s/{}", url_encode(&self.token))
    }
}

/// One breadcrumb segment (`GET /api/v1/nodes/{id}/path`, Phase 1 item
/// 1.6): root folder first, the node itself last.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct PathSegment {
    pub id: String,
    pub name: String,
    /// `file` or `folder`.
    pub kind: String,
}
/// Public share metadata for `GET /api/v1/shares/{token}` (doc 03 §5).
/// The server shape is `ShareView`: the password flag is
/// `has_password`, the shared target arrives as `item` (a minimal
/// `{id, kind, name, detected_mime, category}` view, which parses into
/// [`FileItem`] with the remaining fields defaulted), and the link
/// `token` is echoed back. `session_token` is set only on the unlock
/// response (never on public metadata or preview).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ShareInfo {
    pub token: String,
    pub role: String,
    #[serde(rename = "has_password")]
    pub requires_password: bool,
    pub expired: bool,
    pub revoked: bool,
    pub hide_download: bool,
    pub label: Option<String>,
    pub download_count: u64,
    pub download_limit: Option<u32>,
    #[serde(rename = "item")]
    pub file: Option<FileItem>,
    pub folder_id: Option<String>,
    pub expires_at: Option<i64>,
    pub session_token: Option<String>,
}

/// One comment (top-level or reply), doc 02 FR-M1/M4. A soft-deleted
/// comment arrives with `body: None` and `deleted: true` and renders
/// as a tombstone. Timestamps are epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct Comment {
    pub id: String,
    pub file_id: String,
    pub parent_comment_id: Option<String>,
    pub author_id: String,
    pub author_label: Option<String>,
    /// Author display name from the server's users join
    /// (review-fix round item 4c); `None` renders the locale
    /// "Unknown user" string, never the raw id.
    pub author_name: Option<String>,
    /// Author avatar URL (`None` = initials fallback; review-fix
    /// round item 4c).
    pub author_avatar_url: Option<String>,
    /// Whether this comment is newer than the reader's read marker
    /// (review-fix round item 4c): drives the Unread badge.
    pub is_unread: bool,
    pub body: Option<String>,
    pub resolved: bool,
    pub edited_at: Option<i64>,
    pub deleted_at: Option<String>,
    pub deleted: bool,
    pub created_at: i64,
}

/// Comment list envelope (flattened from the server's thread page;
/// see [`list_comments`]). `last_read_comment_id` now arrives in the
/// response `meta` (review-fix round item 4c); `None` means the
/// reader has no marker yet.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct CommentsResponse {
    pub comments: Vec<Comment>,
    pub last_read_comment_id: Option<String>,
}

/// One comment row as the server sends it (`CommentView`): epoch
/// millisecond timestamps and a `deleted` tombstone flag.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct ServerCommentView {
    id: String,
    file_id: String,
    parent_comment_id: Option<String>,
    author_id: String,
    author_name: Option<String>,
    author_avatar_url: Option<String>,
    is_unread: bool,
    body: Option<String>,
    resolved: bool,
    resolved_at: Option<i64>,
    edited_at: Option<i64>,
    deleted: bool,
    created_at: i64,
    updated_at: i64,
}

impl From<ServerCommentView> for Comment {
    fn from(view: ServerCommentView) -> Self {
        Self {
            id: view.id,
            file_id: view.file_id,
            parent_comment_id: view.parent_comment_id,
            author_id: view.author_id,
            author_label: view.author_name.clone(),
            author_name: view.author_name,
            author_avatar_url: view.author_avatar_url,
            is_unread: view.is_unread,
            body: view.body,
            resolved: view.resolved,
            edited_at: view.edited_at,
            deleted_at: None,
            deleted: view.deleted,
            created_at: view.created_at,
        }
    }
}

/// One thread of the server's comment page: a top-level comment plus
/// its replies (oldest first).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct ServerCommentThread {
    comment: ServerCommentView,
    replies: Vec<ServerCommentView>,
}

/// One activity event (doc 02 FR-L1/L3). `key` + `params` are the
/// server-side template key and parameters (Nextcloud rich-subject
/// pattern); the UI never renders a raw stored payload. The server
/// sends the timestamp as `occurred_at_ms` (epoch milliseconds) and
/// the UTC calendar day as `day` (`YYYY-MM-DD`, used for grouping).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ActivityEvent {
    pub seq: u64,
    pub id: String,
    pub event_type: String,
    pub key: Option<String>,
    pub params: Option<HashMap<String, serde_json::Value>>,
    pub actor_label: Option<String>,
    pub file_name_snapshot: Option<String>,
    pub file_path_snapshot: Option<String>,
    #[serde(rename = "occurred_at_ms")]
    pub occurred_at: i64,
    pub day: String,
    pub file_id: Option<String>,
    /// File size at event time (FL-01; B1 `LogRowView.file_size_bytes`).
    /// `None` for non-file events and for events without a file.
    pub file_size_bytes: Option<u64>,
    /// File category at event time (FL-01; B1
    /// `LogRowView.file_category`). `None` for non-file events.
    pub file_category: Option<String>,
}

/// Search result row (doc 02 FR-Q1). The server renders `excerpt`
/// (`snippet()` over the content) and `name_highlight` (`highlight()`
/// over the name) with match markers; `snippet` is kept for shape
/// compatibility and is unused.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct SearchResult {
    pub id: String,
    pub folder_id: String,
    /// `"file"` or `"folder"` (B1 `SearchHit.kind`); folder rows carry
    /// the folder's own id in `id` and the parent id in `folder_id`.
    pub kind: String,
    pub name: String,
    pub category: Option<String>,
    pub snippet: Option<String>,
    pub excerpt: Option<String>,
    pub name_highlight: Option<String>,
    pub score: Option<f64>,
    /// Thumbnail readiness, same vocabulary as
    /// [`FileItem::thumbnail_status`] (review-fix round item 1).
    pub thumbnail_status: Option<String>,
}

/// The signed-in user's typed profile (`GET /api/v1/me`, Phase 1
/// item 1.2): locale/theme/compression preset as typed fields — no
/// opaque `settings` blob. The legacy auth endpoints still return the
/// blob (see the module docs); [`login`], [`register`] and
/// [`load_session`] fetch `/me` after the auth call, so the profile
/// the app holds is always this typed shape and nothing ever reads
/// the blob.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct UserProfile {
    pub id: String,
    pub email: String,
    pub display_name: Option<String>,
    pub role: String,
    /// Avatar URL served by `GET /api/v1/account/avatar` when the
    /// user has uploaded one (`None` = initials fallback;
    /// review-fix round item 10).
    pub avatar_url: Option<String>,
    pub quota_bytes: Option<u64>,
    /// BCP 47 language code (`en`, `ar`, …) — server-side, follows
    /// the user within a deployment (decision D-05).
    pub locale: Option<String>,
    /// `light` / `dark` / `system` — server-side (decision D-05).
    pub theme: Option<String>,
    pub compression_preset: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The `{"user": ...}` envelope the typed profile endpoints return
/// (`GET /api/v1/me`, `PATCH /api/v1/me`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct UserResponse {
    user: UserProfile,
}

/// The auth endpoints' response body (`POST /api/v1/auth/login`,
/// `POST /api/v1/auth/register`): the legacy profile plus the API
/// JWT. Only the profile's identity is read here — [`login`] and
/// [`register`] immediately fetch `/me` for the typed profile (see
/// the module docs), so the legacy blob never reaches the app.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct AuthResponse {
    user: UserProfile,
}

/// Session introspection (`GET /api/v1/auth/session`, Phase 1 item
/// 1.1): the caller's profile, how they authenticated (`session` /
/// `api_jwt` / `api_key`) and whether they are an admin.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct SessionInfo {
    pub user: UserProfile,
    pub method: String,
    pub is_admin: bool,
}

/// Serde default for `quota_user_editable` (FL-57): editable unless
/// the server says otherwise — matches the server-side default, so an
/// older response that omits the flag never disables editing.
fn default_quota_user_editable() -> bool {
    true
}

/// Typed account settings (`GET/PATCH /api/v1/settings`, Phase 1 item
/// 1.2): locale, theme and compression preset, stored server-side per
/// user (decision D-05). FL-57: `quota_bytes` is the STORED per-user
/// override (`None` = the deployment default cap applies);
/// `quota_user_editable` is the deployment flag that decides whether
/// the user may change it.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct UserSettings {
    pub locale: String,
    pub theme: String,
    pub compression_preset: String,
    pub quota_bytes: Option<u64>,
    #[serde(default = "default_quota_user_editable")]
    pub quota_user_editable: bool,
}

/// Settings patch for `PATCH /api/v1/settings`. Only set fields are
/// sent.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(default)]
pub struct SettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compression_preset: Option<String>,
    /// Tri-state quota override (FL-57): `None` sends nothing (leave
    /// the stored override alone); `Some(None)` sends `null` (reset to
    /// the deployment default); `Some(Some(bytes))` sets the override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_bytes: Option<Option<u64>>,
}

/// The `GET /api/v1/settings` envelope: the settings nested under
/// `"settings"` (inside the `{data, …}` envelope).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct SettingsResponse {
    settings: UserSettings,
}

/// Typed compression settings (`GET/PUT /api/v1/settings/compression`,
/// Phase 1 item 1.2): the effective preset + per-format values.
/// Compression applies to future uploads only
/// (`future_uploads_only: true`, decision D-11).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct CompressionSettings {
    pub preset: String,
    pub jpeg_quality: u8,
    pub png_level: u8,
    pub strip_metadata: bool,
    /// Whether the original file is preserved alongside the
    /// optimized version (restored in the review-fix round, item 11;
    /// defaults to `true`).
    pub keep_original: bool,
    pub future_uploads_only: bool,
}

/// Compression patch for `PUT /api/v1/settings/compression`. Any
/// subset may be sent; omitted fields keep their stored value.
#[derive(Debug, Clone, Serialize, Default)]
#[serde(default)]
pub struct CompressionPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jpeg_quality: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png_level: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strip_metadata: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_original: Option<bool>,
}

/// The `GET/PUT /api/v1/settings/compression` envelope: the
/// compression settings nested under `"compression"` (inside the
/// `{data, …}` envelope).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct CompressionResponse {
    compression: CompressionSettings,
}

/// Storage usage (`GET /api/v1/storage/usage`, Phase 1 item 1.3; FL-57
/// adds the cap). `total_bytes` is the EFFECTIVE cap (stored override,
/// or the deployment default); `quota_user_editable` is the deployment
/// flag. `used_bytes` and the per-category sums count current versions
/// only; `versions_bytes` counts older versions.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct StorageUsage {
    pub used_bytes: u64,
    pub versions_bytes: u64,
    pub by_category: StorageByCategory,
    pub calculated_at: i64,
    pub total_bytes: u64,
    #[serde(default = "default_quota_user_editable")]
    pub quota_user_editable: bool,
}

/// Current-version bytes by file category (`image` / `video` /
/// `audio` / `other`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct StorageByCategory {
    pub image: u64,
    pub video: u64,
    pub audio: u64,
    pub other: u64,
}

/// In-app notification (`GET /api/v1/notifications`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct NotificationItem {
    pub id: String,
    pub kind: String,
    pub file_id: Option<String>,
    #[serde(default)]
    pub actor_id: Option<String>,
    #[serde(default)]
    pub actor_name: Option<String>,
    #[serde(default)]
    pub actor_avatar_url: Option<String>,
    #[serde(default)]
    pub target_kind: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub target_accessible: bool,
    #[serde(default)]
    pub navigation_path: Option<String>,
    /// The shared folder's id, for `share.granted` notifications on
    /// folders (FL-22; B1). `None` for file and comment notifications.
    pub folder_id: Option<String>,
    pub file_name: Option<String>,
    pub comment_id: Option<String>,
    pub is_read: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct UnreadCountResponse {
    unread_count: u64,
}

/// API key record (`GET /api/v1/api-keys`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ApiKeyItem {
    pub id: String,
    pub name: Option<String>,
    pub prefix: String,
    pub scopes: Vec<String>,
    pub root_folder_id: Option<String>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

/// Newly created API key (only response carrying the raw secret key).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ApiKeyCreatedItem {
    pub id: String,
    pub name: Option<String>,
    pub prefix: String,
    pub key: String,
    pub scopes: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct ApiKeyCreatedEnvelope {
    api_key: ApiKeyCreatedItem,
}

/// The `GET /api/v1/storage/usage` envelope: the usage nested under
/// `"storage"` (inside the `{data, …}` envelope).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct StorageResponse {
    storage: StorageUsage,
}

// ---------------------------------------------------------------------------
// Fetch plumbing
// ---------------------------------------------------------------------------

/// Percent-encode a path/query value (RFC 3986 unreserved set kept bare).
pub fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Percent-decode a query value (`+` is a space in query strings).
/// Invalid sequences are kept literal; invalid UTF-8 is lossy.
pub fn url_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| -> Option<u8> {
                    match b {
                        b'0'..=b'9' => Some(b - b'0'),
                        b'a'..=b'f' => Some(b - b'a' + 10),
                        b'A'..=b'F' => Some(b - b'A' + 10),
                        _ => None,
                    }
                };
                match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    (Some(hi), Some(lo)) => {
                        out.push(hi * 16 + lo);
                        i += 3;
                    }
                    _ => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Sleep helper for retries / debouncing, via `setTimeout`.
pub async fn sleep_ms(ms: u64) {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let _ =
                window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms as i32);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// The `{data, meta}` success envelope (doc 10 §6.2). `meta` is kept
/// as a JSON value: paginated calls read `next_page_token` (and, for
/// the comment list, `threads`/`unread_count`) out of it.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct Envelope {
    data: serde_json::Value,
    meta: serde_json::Value,
}

/// The `{error: {code, message, details, request_id}}` error envelope
/// (doc 10 §6.3). `details` carries `{"detail": <message_key>}` for
/// `validation_failed` only.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct ErrorEnvelope {
    error: ErrorDetail,
}

/// One error body, enveloped or flat (the flat `{"code","message"}`
/// shape is the standard error body outside `/api/v1`, kept as a
/// fallback only).
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct ErrorDetail {
    code: Option<String>,
    message: Option<String>,
    #[allow(dead_code)]
    details: Option<serde_json::Value>,
    request_id: Option<String>,
}

/// Parse an error body into an [`ApiError`]; falls back to the status.
/// The enveloped shape is tried first; a flat legacy body second.
fn error_from_response(status: u16, body: &str) -> ApiError {
    if let Ok(parsed) = serde_json::from_str::<ErrorEnvelope>(body)
        && let Some(code) = parsed.error.code
    {
        return ApiError {
            status,
            code: code.trim().to_string(),
            request_id: parsed.error.request_id,
        };
    }
    if let Ok(parsed) = serde_json::from_str::<ErrorDetail>(body)
        && let Some(code) = parsed.code
    {
        return ApiError {
            status,
            code: code.trim().to_string(),
            request_id: parsed.request_id,
        };
    }
    ApiError::from_status(status)
}

/// Parse a success body as the `{data, meta}` envelope and return
/// `(data, meta)`. A body without a `data` key is not a valid
/// `/api/v1` success response.
fn parse_envelope(text: &str) -> Result<(serde_json::Value, serde_json::Value), ApiError> {
    let parsed: Envelope = serde_json::from_str(text).map_err(|_| ApiError {
        status: 0,
        code: "generic".to_string(),
        request_id: None,
    })?;
    if parsed.data.is_null() && !text.contains("\"data\"") {
        return Err(ApiError {
            status: 0,
            code: "generic".to_string(),
            request_id: None,
        });
    }
    Ok((parsed.data, parsed.meta))
}

/// JSON request with a JSON response body. The response is unwrapped
/// from the `{data, meta}` envelope; `data` is deserialized as `T`.
pub async fn fetch_json<T: for<'de> Deserialize<'de>>(
    method: &str,
    url: &str,
    json_body: Option<&str>,
) -> Result<T, ApiError> {
    let body = json_body.map(wasm_bindgen::JsValue::from_str);
    let (status, text) = fetch_raw(method, url, body, Some("application/json")).await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, _) = parse_envelope(&text)?;
    serde_json::from_value(data).map_err(|_| ApiError {
        status,
        code: "generic".to_string(),
        request_id: None,
    })
}

/// JSON request with a paginated response body. The items come from
/// `data`; the cursor for the next page from `meta.next_page_token`.
pub async fn fetch_page<T: for<'de> Deserialize<'de>>(
    method: &str,
    url: &str,
    json_body: Option<&str>,
) -> Result<ListResponse<T>, ApiError> {
    let body = json_body.map(wasm_bindgen::JsValue::from_str);
    let (status, text) = fetch_raw(method, url, body, Some("application/json")).await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, meta) = parse_envelope(&text)?;
    let items = serde_json::from_value(data).map_err(|_| ApiError {
        status,
        code: "generic".to_string(),
        request_id: None,
    })?;
    Ok(ListResponse {
        items,
        next_page_token: meta
            .get("next_page_token")
            .and_then(|token| token.as_str())
            .map(str::to_string),
    })
}

/// JSON request carrying an Idempotency-Key (§2.21): the server
/// replays the first response for a repeated key instead of
/// re-executing, so a retried publish cannot duplicate a post.
pub async fn fetch_json_idempotent<T: for<'de> Deserialize<'de>>(
    method: &str,
    url: &str,
    json_body: Option<&str>,
) -> Result<T, ApiError> {
    let key = format!(
        "{}-{}",
        js_sys::Date::now() as u64,
        (js_sys::Math::random() * crate::constants::IDEMPOTENCY_RANDOM_SCALE) as u64
    );
    let body = json_body.map(wasm_bindgen::JsValue::from_str);
    let (status, text) = fetch_raw_with_headers(
        method,
        url,
        body,
        Some("application/json"),
        &[("Idempotency-Key", key.as_str())],
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, _) = parse_envelope(&text)?;
    serde_json::from_value(data).map_err(|_| ApiError {
        status,
        code: "generic".to_string(),
        request_id: None,
    })
}

/// Delete the caller's account (password-confirmed anonymization,
/// §2.22). Export is a plain download link to `/me/export`.
pub async fn delete_account(password: &str) -> Result<(), ApiError> {
    let payload = serde_json::json!({ "password": password });
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/me"),
        Some(&payload.to_string()),
    )
    .await
}

/// JSON request with no response body expected (204 / empty 200).
pub async fn fetch_empty(method: &str, url: &str, json_body: Option<&str>) -> Result<(), ApiError> {
    let body = json_body.map(wasm_bindgen::JsValue::from_str);
    let (status, text) = fetch_raw(method, url, body, Some("application/json")).await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    Ok(())
}
/// Read the CSRF token from `document.cookie` (Phase 1, item 1.9).
/// `None` when the cookie is absent — anonymous, or a session created
/// before CSRF landed (the next authenticated GET mints the cookie, so
/// a missing token only ever delays the first mutation after login).
/// The cookie lives on `HtmlDocument` in web-sys, not `Document`.
pub fn csrf_token() -> Option<String> {
    let document = web_sys::window()?.document()?;
    let html_document: web_sys::HtmlDocument = document.dyn_into().ok()?;
    let cookies = html_document.cookie().ok()?;
    cookies.split(';').find_map(|part| {
        let part = part.trim();
        part.strip_prefix(&format!("{CSRF_COOKIE_NAME}="))
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

/// Whether `method` is a state-changing HTTP method (CSRF-checked
/// server-side for cookie-authenticated callers; safe methods never
/// carry a token).
fn is_mutating_method(method: &str) -> bool {
    matches!(method, "POST" | "PUT" | "PATCH" | "DELETE")
}

/// Raw request: returns `(status, body_text)`. `content_type` is omitted
/// for `FormData` bodies so the browser sets the multipart boundary.
/// State-changing requests carry the CSRF token from
/// [`csrf_token`] (Phase 1, item 1.9) when one is present; safe
/// methods and anonymous calls send no token header.
async fn fetch_raw(
    method: &str,
    url: &str,
    body: Option<wasm_bindgen::JsValue>,
    content_type: Option<&str>,
) -> Result<(u16, String), ApiError> {
    fetch_raw_with_headers(method, url, body, content_type, &[]).await
}

async fn fetch_raw_with_headers(
    method: &str,
    url: &str,
    body: Option<wasm_bindgen::JsValue>,
    content_type: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Result<(u16, String), ApiError> {
    let opts = RequestInit::new();
    opts.set_method(method);
    opts.set_credentials(RequestCredentials::Include);
    let headers = Headers::new().map_err(|_| ApiError::network())?;
    if let Some(content_type) = content_type {
        headers
            .set("Content-Type", content_type)
            .map_err(|_| ApiError::network())?;
    }
    if is_mutating_method(method)
        && let Some(token) = csrf_token()
    {
        headers
            .set(CSRF_HEADER_NAME, &token)
            .map_err(|_| ApiError::network())?;
    }
    for (name, value) in extra_headers {
        headers.set(name, value).map_err(|_| ApiError::network())?;
    }
    opts.set_headers(&headers);
    if let Some(body) = body {
        opts.set_body(&body);
    }
    let request = Request::new_with_str_and_init(url, &opts).map_err(|_| ApiError::network())?;
    let window = web_sys::window().ok_or_else(ApiError::network)?;
    let response_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| ApiError::network())?;
    let response: Response = response_value.dyn_into().map_err(|_| ApiError::network())?;
    let status = response.status();
    let text_value = JsFuture::from(response.text().map_err(|_| ApiError::network())?)
        .await
        .map_err(|_| ApiError::network())?;
    Ok((status, text_value.as_string().unwrap_or_default()))
}

/// Raw `Response` (status + headers + text) for tus, which reads the
/// `Upload-Offset` / `Location` headers instead of a JSON body.
/// State-changing requests carry the CSRF token from [`csrf_token`]
/// (Phase 1, item 1.9) when one is present, exactly like
/// [`fetch_raw`]; safe methods send no token header.
pub async fn fetch_response(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<wasm_bindgen::JsValue>,
) -> Result<Response, ApiError> {
    let opts = RequestInit::new();
    opts.set_method(method);
    opts.set_credentials(RequestCredentials::Include);
    let csrf = is_mutating_method(method).then(csrf_token).flatten();
    if !headers.is_empty() || csrf.is_some() {
        let header_map = Headers::new().map_err(|_| ApiError::network())?;
        for (name, value) in headers {
            header_map
                .set(name, value)
                .map_err(|_| ApiError::network())?;
        }
        if let Some(token) = csrf {
            header_map
                .set(CSRF_HEADER_NAME, &token)
                .map_err(|_| ApiError::network())?;
        }
        opts.set_headers(&header_map);
    }
    if let Some(body) = body {
        opts.set_body(&body);
    }
    let request = Request::new_with_str_and_init(url, &opts).map_err(|_| ApiError::network())?;
    let window = web_sys::window().ok_or_else(ApiError::network)?;
    let response_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| ApiError::network())?;
    response_value.dyn_into().map_err(|_| ApiError::network())
}

/// Read a response header (tus `Upload-Offset`, `Location`, ...).
pub fn response_header(response: &Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
}

/// Read a response body as text.
pub async fn response_text(response: &Response) -> String {
    match response.text() {
        Ok(promise) => JsFuture::from(promise)
            .await
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Fetch a URL as plain text (FL-04 document preview). Non-2xx
/// responses surface as API errors (a 403 here is a permission
/// denial, a 404 a missing file).
pub async fn fetch_text(url: &str) -> Result<String, ApiError> {
    let response = fetch_response("GET", url, &[], None).await?;
    if !(200..300).contains(&response.status()) {
        let text = response_text(&response).await;
        return Err(error_from_response(response.status(), &text));
    }
    Ok(response_text(&response).await)
}

// ---------------------------------------------------------------------------
// Files and folders (doc 03 §5)
// ---------------------------------------------------------------------------

/// List nodes in a folder, optionally filtered by category, with
/// cursor pagination (doc 02 FR-F8) and server-side sort (Phase 1 item
/// 1.5: `sort` is `created_at` / `updated_at` / `name` / `size`,
/// `order` is `asc` / `desc`). `trash` lists the trash view
/// (`GET /api/v1/trash`) instead of the live list.
pub async fn list_files(
    parent_id: Option<&str>,
    category: Option<&str>,
    trash: bool,
    page_token: Option<&str>,
    sort: Option<&str>,
    order: Option<&str>,
) -> Result<ListResponse<FileItem>, ApiError> {
    list_files_with_scope(
        parent_id, category, None, trash, page_token, sort, order, None, None, None, None,
    )
    .await
}

/// List all files across every folder (`scope=all`), used by the library
/// views (Images, Music, Videos, Recent).
pub async fn list_files_all(
    category: Option<&str>,
    page_token: Option<&str>,
    sort: Option<&str>,
    order: Option<&str>,
) -> Result<ListResponse<FileItem>, ApiError> {
    list_files_with_scope(
        None,
        category,
        Some("all"),
        false,
        page_token,
        sort,
        order,
        None,
        None,
        None,
        None,
    )
    .await
}

// Eleven query parameters mirror the server's list surface; a params
// struct would only move the same fields elsewhere.
#[allow(clippy::too_many_arguments)]
async fn list_files_with_scope(
    parent_id: Option<&str>,
    category: Option<&str>,
    scope: Option<&str>,
    trash: bool,
    page_token: Option<&str>,
    sort: Option<&str>,
    order: Option<&str>,
    classification: Option<&str>,
    genre: Option<&str>,
    artist: Option<&str>,
    album: Option<&str>,
) -> Result<ListResponse<FileItem>, ApiError> {
    let mut pairs: Vec<(String, String)> =
        vec![("page_size".to_string(), PAGE_SIZE_DEFAULT.to_string())];
    if let Some(parent_id) = parent_id {
        pairs.push(("parent_id".to_string(), parent_id.to_string()));
    }
    if let Some(category) = category {
        pairs.push(("category".to_string(), category.to_string()));
    }
    if let Some(scope) = scope {
        pairs.push(("scope".to_string(), scope.to_string()));
    }
    if let Some(classification) = classification {
        pairs.push(("classification".to_string(), classification.to_string()));
    }
    if let Some(genre) = genre {
        pairs.push(("genre".to_string(), genre.to_string()));
    }
    if let Some(artist) = artist {
        pairs.push(("artist".to_string(), artist.to_string()));
    }
    if let Some(album) = album {
        pairs.push(("album".to_string(), album.to_string()));
    }
    if let Some(sort) = sort {
        pairs.push(("sort".to_string(), sort.to_string()));
    }
    if let Some(order) = order {
        pairs.push(("order".to_string(), order.to_string()));
    }
    if let Some(token) = page_token {
        pairs.push(("page_token".to_string(), token.to_string()));
    }
    let query = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", url_encode(key), url_encode(value)))
        .collect::<Vec<String>>()
        .join("&");
    let path = if trash { "trash" } else { "nodes" };
    fetch_page::<FileItem>("GET", &format!("{API_BASE}/{path}?{query}"), None).await
}

/// Cursor-paginated live files marked favorite by the signed-in user.
/// Server order is newest favorite first (`favorited_at` desc).
pub async fn list_favorites(page_token: Option<&str>) -> Result<ListResponse<FileItem>, ApiError> {
    let query = match page_token {
        Some(token) => format!(
            "page_size={PAGE_SIZE_DEFAULT}&page_token={}",
            url_encode(token)
        ),
        None => format!("page_size={PAGE_SIZE_DEFAULT}"),
    };
    fetch_page::<FileItem>("GET", &format!("{API_BASE}/favorites?{query}"), None).await
}

/// Mark a file as favorite. The server operation is idempotent.
pub async fn add_favorite(file_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "PUT",
        &format!("{API_BASE}/files/{}/favorite", url_encode(file_id)),
        None,
    )
    .await
}

/// Remove a favorite. The server operation is idempotent.
pub async fn remove_favorite(file_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/files/{}/favorite", url_encode(file_id)),
        None,
    )
    .await
}

/// Mark a folder as favorite (FL-44). The server operation is
/// idempotent; the root folder is rejected (422).
pub async fn add_favorite_folder(folder_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "PUT",
        &format!("{API_BASE}/folders/{}/favorite", url_encode(folder_id)),
        None,
    )
    .await
}

/// Remove a folder favorite (FL-44). The server operation is idempotent.
pub async fn remove_favorite_folder(folder_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/folders/{}/favorite", url_encode(folder_id)),
        None,
    )
    .await
}

// ---------------------------------------------------------------------------
// Shared with me & grants (FL-20/21)
// ---------------------------------------------------------------------------

/// One node shared with the signed-in user (`GET /api/v1/shared-with-me`,
/// B1). `id` is the GRANT id; the node itself is `node_id`.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct SharedWithMeItem {
    pub id: String,
    pub node_id: String,
    pub kind: String,
    pub name: String,
    pub role: String,
    pub granted_by: String,
    pub created_at: i64,
    pub category: Option<String>,
    pub size_bytes: Option<i64>,
}

impl SharedWithMeItem {
    /// Render the shared node as a [`FileItem`] for `FileBrowser`:
    /// capabilities follow the grant role (viewer: download, favorite,
    /// comment; editor: additionally rename, move, delete — sharing
    /// stays owner-only, so `can_share` is false). `is_favorite` is
    /// false: the shared view does not enrich favorites.
    pub fn into_file_item(self) -> FileItem {
        let editor = self.role == "editor";
        let capabilities = Capabilities {
            can_download: true,
            can_rename: editor,
            can_move: editor,
            can_delete: editor,
            can_share: false,
            can_favorite: true,
            can_restore: false,
            can_comment: true,
            can_broadcast: true,
            can_debate: true,
            can_print: true,
        };
        FileItem {
            id: self.node_id,
            name: self.name,
            kind: self.kind,
            category: self.category,
            size_bytes: self
                .size_bytes
                .map(|value| u64::try_from(value).unwrap_or(0))
                .unwrap_or(0),
            created_at: self.created_at,
            updated_at: self.created_at,
            capabilities,
            ..Default::default()
        }
    }
}

/// Nodes shared with the signed-in user (`GET /api/v1/shared-with-me`).
pub async fn list_shared_with_me(
    page_token: Option<&str>,
) -> Result<ListResponse<SharedWithMeItem>, ApiError> {
    let query = match page_token {
        Some(token) => format!(
            "page_size={PAGE_SIZE_DEFAULT}&page_token={}",
            url_encode(token)
        ),
        None => format!("page_size={PAGE_SIZE_DEFAULT}"),
    };
    fetch_page::<SharedWithMeItem>("GET", &format!("{API_BASE}/shared-with-me?{query}"), None).await
}

/// One grant on a node (`GET /api/v1/nodes/{id}/shares`, B1).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct GrantItem {
    pub id: String,
    pub node_kind: String,
    pub node_id: String,
    pub grantee_user_id: String,
    pub role: String,
    pub granted_by: String,
    pub created_at: i64,
}

/// Grant a user access to a node (`POST /api/v1/nodes/{id}/shares`,
/// FL-20). The grantee is a USER ID: no lookup-by-email endpoint
/// exists, so the UI accepts a user id (see the run log follow-up).
pub async fn create_grant(
    node_id: &str,
    grantee_user_id: &str,
    role: &str,
) -> Result<GrantItem, ApiError> {
    let body = serde_json::json!({
        "grantee_user_id": grantee_user_id,
        "role": role,
    });
    fetch_json::<GrantItem>(
        "POST",
        &format!("{API_BASE}/nodes/{}/shares", url_encode(node_id)),
        Some(&body.to_string()),
    )
    .await
}

/// List the grants on one node (`GET /api/v1/nodes/{id}/shares`).
pub async fn list_grants(node_id: &str) -> Result<ListResponse<GrantItem>, ApiError> {
    fetch_page::<GrantItem>(
        "GET",
        &format!("{API_BASE}/nodes/{}/shares", url_encode(node_id)),
        None,
    )
    .await
}

/// Revoke a grant (`DELETE /api/v1/shares/{share_id}`).
pub async fn revoke_grant(share_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/shares/{}", url_encode(share_id)),
        None,
    )
    .await
}

// ---------------------------------------------------------------------------
// Bulk trash & ZIP download (FL-23/FL-26, FL-37)
// ---------------------------------------------------------------------------

/// One item's result in a bulk trash operation (B1
/// `BulkTrashItemResult`): `status` is `"ok"` or `"failed"`, `reason`
/// a message key on failure.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct BulkTrashItemResult {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub reason: Option<String>,
}

/// The outcome of a bulk trash operation (B1 `BulkTrashOutcome`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct BulkTrashOutcome {
    pub results: Vec<BulkTrashItemResult>,
    pub succeeded: usize,
    pub failed: usize,
}

async fn bulk_trash(action: &str, ids: &[String]) -> Result<BulkTrashOutcome, ApiError> {
    let body = serde_json::json!({ "ids": ids });
    fetch_json::<BulkTrashOutcome>(
        "POST",
        &format!("{API_BASE}/trash/{action}"),
        Some(&body.to_string()),
    )
    .await
}

/// Restore a batch of trashed nodes (`POST /api/v1/trash/restore`,
/// FL-37). Per-item results: one failure never rolls back the others.
pub async fn bulk_restore_trash(ids: &[String]) -> Result<BulkTrashOutcome, ApiError> {
    bulk_trash("restore", ids).await
}

/// Permanently delete a batch of trashed nodes
/// (`POST /api/v1/trash/delete`, FL-23).
pub async fn bulk_delete_trash(ids: &[String]) -> Result<BulkTrashOutcome, ApiError> {
    bulk_trash("delete", ids).await
}

/// Download several nodes as one ZIP (`POST /api/v1/nodes/download-zip`,
/// FL-26). The response is a blob, not JSON: it is saved via an
/// object URL + anchor click as `download.zip` (the backend's
/// `DOWNLOAD_ZIP_FILENAME`). Single files keep their direct link.
pub async fn download_zip(ids: &[String]) -> Result<(), ApiError> {
    let body = serde_json::json!({ "ids": ids });
    let response = fetch_response(
        "POST",
        &format!("{API_BASE}/nodes/download-zip"),
        &[("Content-Type", "application/json")],
        Some(wasm_bindgen::JsValue::from_str(&body.to_string())),
    )
    .await?;
    if !(200..300).contains(&response.status()) {
        let text = response_text(&response).await;
        return Err(error_from_response(response.status(), &text));
    }
    let blob_promise = response.blob().map_err(|_| ApiError::network())?;
    let blob = JsFuture::from(blob_promise)
        .await
        .map_err(|_| ApiError::network())?;
    let blob: web_sys::Blob = blob.dyn_into().map_err(|_| ApiError::network())?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| ApiError::network())?;
    let document = web_sys::window()
        .ok_or_else(ApiError::network)?
        .document()
        .ok_or_else(ApiError::network)?;
    let anchor = document
        .create_element("a")
        .map_err(|_| ApiError::network())?;
    anchor
        .set_attribute("href", &url)
        .map_err(|_| ApiError::network())?;
    anchor
        .set_attribute("download", "download.zip")
        .map_err(|_| ApiError::network())?;
    let anchor: web_sys::HtmlElement = anchor.dyn_into().map_err(|_| ApiError::network())?;
    anchor.click();
    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

// ---------------------------------------------------------------------------
// Notification preferences & activity categories (FL-34, FL-36)
// ---------------------------------------------------------------------------

/// One per-kind notification preference (B1).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(default)]
pub struct NotificationPreference {
    pub kind: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct PreferencesResponse {
    preferences: Vec<NotificationPreference>,
}

/// The caller's per-kind notification preferences
/// (`GET /api/v1/notifications/preferences`).
pub async fn get_notification_preferences() -> Result<Vec<NotificationPreference>, ApiError> {
    let response = fetch_json::<PreferencesResponse>(
        "GET",
        &format!("{API_BASE}/notifications/preferences"),
        None,
    )
    .await?;
    Ok(response.preferences)
}

/// Save per-kind notification preferences
/// (`PATCH /api/v1/notifications/preferences`).
pub async fn set_notification_preferences(
    preferences: &[NotificationPreference],
) -> Result<Vec<NotificationPreference>, ApiError> {
    let body = serde_json::json!({ "preferences": preferences });
    let response = fetch_json::<PreferencesResponse>(
        "PATCH",
        &format!("{API_BASE}/notifications/preferences"),
        Some(&body.to_string()),
    )
    .await?;
    Ok(response.preferences)
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct CategoriesResponse {
    categories: Vec<String>,
}

/// The activity categories that have at least one visible event
/// (`GET /api/v1/activity/categories`, FL-36).
pub async fn list_activity_categories() -> Result<Vec<String>, ApiError> {
    let response =
        fetch_json::<CategoriesResponse>("GET", &format!("{API_BASE}/activity/categories"), None)
            .await?;
    Ok(response.categories)
}

/// Fetch one node's metadata.
pub async fn get_file(id: &str) -> Result<FileItem, ApiError> {
    fetch_json::<FileItem>("GET", &format!("{API_BASE}/nodes/{}", url_encode(id)), None).await
}

/// Create a folder (`POST /api/v1/folders`, Phase 1 item 1.1): a
/// dedicated route, no longer the folder MIME payload on the upload
/// route. `parent_id` is omitted for the root folder.
pub async fn create_folder(name: &str, parent_id: Option<&str>) -> Result<FileItem, ApiError> {
    let body = serde_json::json!({
        "kind": "folder",
        "name": name,
        "parent_id": parent_id,
    });
    fetch_json::<FileItem>(
        "POST",
        &format!("{API_BASE}/folders"),
        Some(&body.to_string()),
    )
    .await
}

/// Rename a file or folder (doc 02 FR-F5: `base_version` for
/// optimistic concurrency; a stale base returns 409). Moving is a
/// separate operation now — see [`move_node`].
pub async fn update_file(
    id: &str,
    name: Option<&str>,
    base_version: u64,
) -> Result<FileItem, ApiError> {
    let body = serde_json::json!({
        "name": name,
        "base_version": base_version,
    });
    fetch_json::<FileItem>(
        "PATCH",
        &format!("{API_BASE}/nodes/{}", url_encode(id)),
        Some(&body.to_string()),
    )
    .await
}

/// Move a file or folder to another folder (`POST /api/v1/nodes/{id}/move`,
/// Phase 1 item 1.6). `parent_id` is `None` for the root folder — the
/// key is always sent (`null` = root), because the endpoint rejects a
/// missing key. `base_version` is the optimistic-concurrency guard.
pub async fn move_node(
    id: &str,
    parent_id: Option<&str>,
    base_version: u64,
) -> Result<FileItem, ApiError> {
    let body = serde_json::json!({
        "parent_id": parent_id,
        "base_version": base_version,
    });
    fetch_json::<FileItem>(
        "POST",
        &format!("{API_BASE}/nodes/{}/move", url_encode(id)),
        Some(&body.to_string()),
    )
    .await
}

/// Breadcrumb path for a file or folder (`GET /api/v1/nodes/{id}/path`,
/// Phase 1 item 1.6): the root folder first, the node itself last.
pub async fn get_node_path(id: &str) -> Result<Vec<PathSegment>, ApiError> {
    fetch_json::<Vec<PathSegment>>(
        "GET",
        &format!("{API_BASE}/nodes/{}/path", url_encode(id)),
        None,
    )
    .await
}

/// Move a file or folder to trash (`permanent=true` permanently deletes
/// it through the trash route; doc 02 FR-F6). The permanent form only
/// accepts already-trashed items (the 30-day retention gate answers
/// 409 otherwise).
pub async fn delete_file(id: &str, permanent: bool) -> Result<(), ApiError> {
    if permanent {
        fetch_empty(
            "DELETE",
            &format!("{API_BASE}/trash/{}", url_encode(id)),
            None,
        )
        .await
    } else {
        fetch_empty(
            "DELETE",
            &format!("{API_BASE}/nodes/{}", url_encode(id)),
            None,
        )
        .await
    }
}

/// Restore a trashed file (`POST /api/v1/trash/{id}/restore`).
pub async fn restore_file(id: &str) -> Result<FileItem, ApiError> {
    fetch_json::<FileItem>(
        "POST",
        &format!("{API_BASE}/trash/{}/restore", url_encode(id)),
        None,
    )
    .await
}

/// List a file's versions (doc 03 §5).
pub async fn list_versions(id: &str) -> Result<ListResponse<FileVersion>, ApiError> {
    fetch_page::<FileVersion>(
        "GET",
        &format!("{API_BASE}/files/{}/versions", url_encode(id)),
        None,
    )
    .await
}

/// Restore an old version (doc 03 §5).
pub async fn restore_version(id: &str, version_id: &str) -> Result<FileItem, ApiError> {
    fetch_json::<FileItem>(
        "POST",
        &format!(
            "{API_BASE}/files/{}/versions/{}/restore",
            url_encode(id),
            url_encode(version_id)
        ),
        None,
    )
    .await
}

/// Small-file multipart upload (doc 02 FR-F2 (a)). The file bytes travel
/// as `FormData`; no `Content-Type` is set by hand (boundary). The
/// created file arrives in the `{data, …}` envelope.
/// Small-file upload (`POST /api/v1/files`, multipart). The
/// `relative_path` is the `webkitRelativePath` of a folder upload
/// (FL-35): the server recreates the folder tree during
/// finalisation; `None` uploads into `parent_id` directly.
pub async fn upload_small(
    parent_id: Option<&str>,
    file: &web_sys::File,
    relative_path: Option<&str>,
) -> Result<FileItem, ApiError> {
    let form = web_sys::FormData::new().map_err(|_| ApiError::network())?;
    form.append_with_blob_and_filename("file", file, &file.name())
        .map_err(|_| ApiError::network())?;
    if let Some(parent_id) = parent_id {
        form.append_with_str("parent_id", parent_id)
            .map_err(|_| ApiError::network())?;
    }
    if let Some(relative_path) = relative_path {
        form.append_with_str("relative_path", relative_path)
            .map_err(|_| ApiError::network())?;
    }
    let body: wasm_bindgen::JsValue = form.into();
    let (status, text) = fetch_raw("POST", &format!("{API_BASE}/files"), Some(body), None).await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, _) = parse_envelope(&text)?;
    serde_json::from_value(data).map_err(|_| ApiError {
        status,
        code: "generic".to_string(),
        request_id: None,
    })
}

// ---------------------------------------------------------------------------
// Shares (doc 03 §5)
// ---------------------------------------------------------------------------

/// Create a share link for a file or folder.
pub async fn create_share(request: &ShareCreateRequest) -> Result<ShareLink, ApiError> {
    let body = serde_json::to_string(request).map_err(|_| ApiError {
        status: 0,
        code: "generic".to_string(),
        request_id: None,
    })?;
    fetch_json::<ShareLink>("POST", &format!("{API_BASE}/shares"), Some(&body)).await
}

/// List a file's share links (ASSUMED endpoint; NEED N5).
pub async fn list_shares(file_id: &str) -> Result<ListResponse<ShareLink>, ApiError> {
    fetch_page::<ShareLink>(
        "GET",
        &format!("{API_BASE}/files/{}/shares", url_encode(file_id)),
        None,
    )
    .await
}

/// List the caller's own share links (`GET /api/v1/shares`, Phase 1
/// item 1.8), newest first by default. See [`OwnShareLink`]: the
/// Manage-links surface is Phase 4, so this is currently unused by
/// any view.
#[allow(dead_code)]
pub async fn list_own_shares(
    page_token: Option<&str>,
) -> Result<ListResponse<OwnShareLink>, ApiError> {
    let query = match page_token {
        Some(token) => format!(
            "page_size={PAGE_SIZE_DEFAULT}&page_token={}",
            url_encode(token)
        ),
        None => format!("page_size={PAGE_SIZE_DEFAULT}"),
    };
    fetch_page::<OwnShareLink>("GET", &format!("{API_BASE}/shares?{query}"), None).await
}

/// Revoke a share link (doc 03 §5).
pub async fn revoke_share(share_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/shares/{}", url_encode(share_id)),
        None,
    )
    .await
}

/// Public share metadata (no auth; doc 03 §5).
pub async fn get_share(token: &str) -> Result<ShareInfo, ApiError> {
    fetch_json::<ShareInfo>(
        "GET",
        &format!("{API_BASE}/shares/{}", url_encode(token)),
        None,
    )
    .await
}

/// Unlock a password-protected share (doc 03 §5). Returns the share
/// metadata with the minted session attached (`session_token`); a wrong
/// password is a 401/403 with a code.
pub async fn unlock_share(token: &str, password: &str) -> Result<ShareInfo, ApiError> {
    let body = serde_json::json!({ "password": password });
    fetch_json::<ShareInfo>(
        "POST",
        &format!("{API_BASE}/shares/{}/unlock", url_encode(token)),
        Some(&body.to_string()),
    )
    .await
}

/// Upload a file into a file-drop (`uploader`) share (ASSUMED endpoint;
/// NEED N5). No listing is ever fetched for this role (doc 02 FR-S1).
/// `session` is the unlock session token for password-protected links;
/// when present it travels as a `?session=` query parameter.
pub async fn upload_to_share(
    token: &str,
    file: &web_sys::File,
    session: Option<&str>,
) -> Result<FileItem, ApiError> {
    let form = web_sys::FormData::new().map_err(|_| ApiError::network())?;
    form.append_with_blob_and_filename("file", file, &file.name())
        .map_err(|_| ApiError::network())?;
    let body: wasm_bindgen::JsValue = form.into();
    let mut url = format!("{API_BASE}/shares/{}/upload", url_encode(token));
    if let Some(session) = session {
        url.push_str(&format!("?session={}", url_encode(session)));
    }
    let (status, text) = fetch_raw("POST", &url, Some(body), None).await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, _) = parse_envelope(&text)?;
    serde_json::from_value(data).map_err(|_| ApiError {
        status,
        code: "generic".to_string(),
        request_id: None,
    })
}

// ---------------------------------------------------------------------------
// Comments (doc 03 §5)
// ---------------------------------------------------------------------------

/// Fetch a file's comment threads (one level; doc 02 FR-M1). The
/// server returns the threads as the enveloped `data` array (the
/// envelope unwraps the comment page's `threads` key — see
/// `crates/server/src/routes/envelope.rs`); threads are flattened
/// here into [`CommentsResponse::comments`] — each top-level comment
/// followed by its replies, with the replies' `parent_comment_id`
/// set to the thread comment's id. The reader's `last_read_comment_id`
/// arrives in `meta` (review-fix round item 4c) and drives the Unread
/// badges; listing advances the marker to the newest comment seen
/// (forward-only), so opening the Comments tab is already marking
/// read — no explicit mark-read call is needed.
pub async fn list_comments(file_id: &str) -> Result<CommentsResponse, ApiError> {
    // `include_deleted=true`: deleted top-level comments must come
    // back as tombstones (FR-M4) — without it the server omits them
    // and a just-deleted comment vanishes instead of rendering the
    // "Comment deleted" tombstone.
    let url = format!(
        "{API_BASE}/files/{}/comments?include_deleted=true",
        url_encode(file_id)
    );
    // The threads live in `data`, the read marker in `meta`, so the
    // envelope must be read raw instead of through `fetch_json`.
    let (status, text) = fetch_raw("GET", &url, None, Some("application/json")).await?;
    let (data, meta) = parse_envelope(&text)?;
    let threads: Vec<ServerCommentThread> = serde_json::from_value(data).map_err(|_| ApiError {
        status,
        code: "generic".to_string(),
        request_id: None,
    })?;
    let mut comments = Vec::new();
    for thread in threads {
        let top_id = thread.comment.id.clone();
        comments.push(Comment::from(thread.comment));
        for reply in thread.replies {
            let mut reply = Comment::from(reply);
            reply.parent_comment_id = Some(top_id.clone());
            comments.push(reply);
        }
    }
    Ok(CommentsResponse {
        comments,
        last_read_comment_id: meta
            .get("last_read_comment_id")
            .and_then(|value| value.as_str())
            .map(str::to_string),
    })
}

/// Post a top-level comment.
pub async fn post_comment(file_id: &str, body: &str) -> Result<Comment, ApiError> {
    let payload = serde_json::json!({ "body": body });
    fetch_json::<Comment>(
        "POST",
        &format!("{API_BASE}/files/{}/comments", url_encode(file_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Post a reply, or resolve/reopen a thread (doc 03 §5: the reply
/// endpoint carries an optional `{"action": "resolve" | "reopen"}`).
pub async fn post_reply(
    file_id: &str,
    comment_id: &str,
    body: Option<&str>,
    action: Option<&str>,
) -> Result<Comment, ApiError> {
    let payload = serde_json::json!({ "body": body, "action": action });
    fetch_json::<Comment>(
        "POST",
        &format!(
            "{API_BASE}/files/{}/comments/{}/replies",
            url_encode(file_id),
            url_encode(comment_id)
        ),
        Some(&payload.to_string()),
    )
    .await
}

/// Edit a comment (author only; sets `edited_at`, doc 02 FR-M4).
pub async fn edit_comment(
    file_id: &str,
    comment_id: &str,
    body: &str,
) -> Result<Comment, ApiError> {
    let payload = serde_json::json!({ "body": body });
    fetch_json::<Comment>(
        "PATCH",
        &format!(
            "{API_BASE}/files/{}/comments/{}",
            url_encode(file_id),
            url_encode(comment_id)
        ),
        Some(&payload.to_string()),
    )
    .await
}

/// Soft-delete a comment (author or file owner; renders as a tombstone,
/// doc 02 FR-M4).
pub async fn delete_comment(file_id: &str, comment_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/files/{}/comments/{}",
            url_encode(file_id),
            url_encode(comment_id)
        ),
        None,
    )
    .await
}

/// Per-file timeline (doc 02 FR-L1/L5), cursor-paginated. The server
/// returns `{rows, days, next_page_token}`; the rows arrive as the
/// enveloped `data` and the cursor from `meta.next_page_token`, so
/// the result maps onto the shared [`ListResponse`] shape here.
pub async fn list_file_activity(
    file_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<ActivityEvent>, ApiError> {
    let query = match page_token {
        Some(token) => format!(
            "?page_size={PAGE_SIZE_DEFAULT}&page_token={}",
            url_encode(token)
        ),
        None => format!("?page_size={PAGE_SIZE_DEFAULT}"),
    };
    fetch_page::<ActivityEvent>(
        "GET",
        &format!("{API_BASE}/files/{}/activity{query}", url_encode(file_id)),
        None,
    )
    .await
}

/// One row of the server's comprehensive log (`LogRowView`,
/// `GET /api/v1/activity`): the event type arrives as `action`,
/// template parameters as `details`, and there is no `day` — the
/// caller derives it from `occurred_at_ms`. The same shape is
/// returned by `GET /api/v1/activity/{id}` (see
/// [`get_activity_event`]).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct ServerLogRow {
    seq: u64,
    id: String,
    #[serde(rename = "occurred_at_ms")]
    occurred_at: i64,
    actor_label: Option<String>,
    action: String,
    details: serde_json::Value,
    file_id: Option<String>,
    file_name_snapshot: Option<String>,
    file_path_snapshot: Option<String>,
    file_size_bytes: Option<u64>,
    file_category: Option<String>,
}

impl ServerLogRow {
    /// Map a log row onto the shared [`ActivityEvent`] shape: `action`
    /// becomes the template `key`, `details` the template `params`,
    /// and `day` is derived from the timestamp (UTC).
    fn into_event(self) -> ActivityEvent {
        let params = match self.details {
            serde_json::Value::Object(map) => Some(
                map.into_iter()
                    .collect::<HashMap<String, serde_json::Value>>(),
            ),
            _ => None,
        };
        let day = crate::format::format_timestamp_ms(self.occurred_at)
            .get(..10)
            .unwrap_or("")
            .to_string();
        ActivityEvent {
            seq: self.seq,
            id: self.id,
            event_type: String::new(),
            key: Some(self.action),
            params,
            actor_label: self.actor_label,
            file_name_snapshot: self.file_name_snapshot,
            file_path_snapshot: self.file_path_snapshot,
            occurred_at: self.occurred_at,
            day,
            file_id: self.file_id,
            file_size_bytes: self.file_size_bytes,
            file_category: self.file_category,
        }
    }
}

// ---------------------------------------------------------------------------
// Activity (doc 03 §5)
// ---------------------------------------------------------------------------

/// One activity event (`GET /api/v1/activity/{id}`, Phase 1 item 1.7):
/// the same `LogRowView` shape as the log list, mapped onto the
/// shared [`ActivityEvent`]. Non-admin callers see only their own
/// rows; any other id is `not_found`.
pub async fn get_activity_event(id: &str) -> Result<ActivityEvent, ApiError> {
    let row = fetch_json::<ServerLogRow>(
        "GET",
        &format!("{API_BASE}/activity/{}", url_encode(id)),
        None,
    )
    .await?;
    Ok(row.into_event())
}

/// Comprehensive log with filters (doc 02 FR-L6). `category` is one of
/// the event-catalogue categories; `from`/`to` are ISO dates
/// ("YYYY-MM-DD") from the date inputs. They are converted here to
/// epoch-ms day bounds — `from` = start of day, `to` = end of day
/// inclusive — because the server's `LogQuery` expects epoch
/// milliseconds, never date strings. The server returns
/// `{rows, next_page_token}` with `LogRowView` rows; rows are mapped
/// onto the shared [`ListResponse`] shape here (the template `key` comes
/// from the row's `action`, `day` is derived from the timestamp).
pub async fn list_activity(
    category: Option<&str>,
    actor_id: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<ActivityEvent>, ApiError> {
    let mut pairs: Vec<(String, String)> =
        vec![("page_size".to_string(), PAGE_SIZE_DEFAULT.to_string())];
    if let Some(category) = category {
        pairs.push(("category".to_string(), category.to_string()));
    }
    if let Some(actor_id) = actor_id {
        pairs.push(("actor_id".to_string(), actor_id.to_string()));
    }
    if let Some(from) = from
        && let Some(from_ms) = date_to_epoch_ms(from)
    {
        pairs.push(("from".to_string(), from_ms.to_string()));
    }
    if let Some(to) = to
        && let Some(to_ms) = date_to_epoch_ms(to)
    {
        // End of the day, inclusive (the server filters
        // `occurred_at <= to`).
        pairs.push(("to".to_string(), (to_ms + MILLIS_PER_DAY - 1).to_string()));
    }
    if let Some(token) = page_token {
        pairs.push(("page_token".to_string(), token.to_string()));
    }
    let query = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", url_encode(key), url_encode(value)))
        .collect::<Vec<String>>()
        .join("&");
    let page =
        fetch_page::<ServerLogRow>("GET", &format!("{API_BASE}/activity?{query}"), None).await?;
    Ok(ListResponse {
        items: page
            .items
            .into_iter()
            .map(ServerLogRow::into_event)
            .collect(),
        next_page_token: page.next_page_token,
    })
}

// ---------------------------------------------------------------------------
// Search (doc 03 §5)
// ---------------------------------------------------------------------------

/// Scoped BM25 search (by folder subtree and/or media category).
pub async fn search_scoped(
    query: &str,
    scope: Option<&str>,
    parent_id: Option<&str>,
    kind: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<SearchResult>, ApiError> {
    let mut pairs: Vec<(String, String)> = vec![
        ("q".to_string(), query.to_string()),
        ("page_size".to_string(), PAGE_SIZE_DEFAULT.to_string()),
    ];
    if let Some(scope) = scope {
        pairs.push(("scope".to_string(), scope.to_string()));
    }
    if let Some(parent_id) = parent_id {
        pairs.push(("parent_id".to_string(), parent_id.to_string()));
    }
    if let Some(kind) = kind {
        pairs.push(("kind".to_string(), kind.to_string()));
    }
    if let Some(token) = page_token {
        pairs.push(("page_token".to_string(), token.to_string()));
    }
    let query_string = pairs
        .iter()
        .map(|(key, value)| format!("{}={}", url_encode(key), url_encode(value)))
        .collect::<Vec<String>>()
        .join("&");
    fetch_page::<SearchResult>("GET", &format!("{API_BASE}/search?{query_string}"), None).await
}

// ---------------------------------------------------------------------------
// Notifications & API keys
// ---------------------------------------------------------------------------

pub async fn list_notifications(
    page_token: Option<&str>,
) -> Result<ListResponse<NotificationItem>, ApiError> {
    let query = match page_token {
        Some(token) => format!(
            "page_size={PAGE_SIZE_DEFAULT}&page_token={}",
            url_encode(token)
        ),
        None => format!("page_size={PAGE_SIZE_DEFAULT}"),
    };
    fetch_page::<NotificationItem>("GET", &format!("{API_BASE}/notifications?{query}"), None).await
}

pub async fn get_unread_notification_count() -> Result<u64, ApiError> {
    let response = fetch_json::<UnreadCountResponse>(
        "GET",
        &format!("{API_BASE}/notifications/unread-count"),
        None,
    )
    .await?;
    Ok(response.unread_count)
}

pub async fn mark_notification_read(id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "POST",
        &format!("{API_BASE}/notifications/{}/read", url_encode(id)),
        None,
    )
    .await
}

pub async fn mark_all_notifications_read() -> Result<(), ApiError> {
    fetch_empty("POST", &format!("{API_BASE}/notifications/read-all"), None).await
}

pub async fn list_api_keys() -> Result<ListResponse<ApiKeyItem>, ApiError> {
    fetch_page::<ApiKeyItem>("GET", &format!("{API_BASE}/api-keys"), None).await
}

/// Create an API key with the scopes the user picked in Settings
/// (from `constants::API_KEY_SCOPES`; the server validates them
/// against `crates/core/data/api-scopes.json` and rejects an empty
/// or unknown set). The previous hardcoded list carried the invalid
/// `shares:write` scope, so every Settings-UI creation failed
/// validation.
pub async fn create_api_key(
    name: Option<&str>,
    scopes: &[String],
) -> Result<ApiKeyCreatedItem, ApiError> {
    let body = serde_json::json!({
        "name": name,
        "scopes": scopes,
    });
    let response = fetch_json::<ApiKeyCreatedEnvelope>(
        "POST",
        &format!("{API_BASE}/api-keys"),
        Some(&body.to_string()),
    )
    .await?;
    Ok(response.api_key)
}

pub async fn revoke_api_key(id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/api-keys/{}", url_encode(id)),
        None,
    )
    .await
}

// ---------------------------------------------------------------------------
// Auth + users (doc 03 §5)
// ---------------------------------------------------------------------------

/// Register with email + password (doc 02 FR-A1). The auth endpoint
/// returns the legacy profile (opaque `settings` blob); the typed
/// profile is fetched from `/me` afterwards (see the module docs)
/// and returned.
pub async fn register(
    email: &str,
    password: &str,
    display_name: &str,
) -> Result<UserProfile, ApiError> {
    let body = serde_json::json!({
        "email": email,
        "password": password,
        "display_name": display_name,
    });
    fetch_json::<AuthResponse>(
        "POST",
        &format!("{API_BASE}/auth/register"),
        Some(&body.to_string()),
    )
    .await?;
    get_me().await
}

/// Log in (doc 02 FR-A1). The session is a cookie; nothing is stored in
/// JS (doc 02 FR-A2). Like [`register`], the legacy auth response is
/// followed by a `/me` fetch for the typed profile.
pub async fn login(email: &str, password: &str) -> Result<UserProfile, ApiError> {
    let body = serde_json::json!({ "email": email, "password": password });
    fetch_json::<AuthResponse>(
        "POST",
        &format!("{API_BASE}/auth/login"),
        Some(&body.to_string()),
    )
    .await?;
    get_me().await
}

/// Log out; the session is revoked server-side (doc 02 FR-A3).
pub async fn logout() -> Result<(), ApiError> {
    fetch_empty("POST", &format!("{API_BASE}/auth/logout"), None).await
}

/// Change password (ASSUMED endpoint; NEED N6).
pub async fn change_password(current: &str, new: &str) -> Result<(), ApiError> {
    let body = serde_json::json!({ "current_password": current, "new_password": new });
    fetch_empty(
        "POST",
        &format!("{API_BASE}/auth/change-password"),
        Some(&body.to_string()),
    )
    .await
}

/// Session introspection (`GET /api/v1/auth/session`, Phase 1 item
/// 1.1): the caller, how they authenticated, and whether they are an
/// admin. 401 with no (or an invalid) credential. The profile inside
/// is the legacy shape (opaque blob) — callers that need typed
/// locale/theme use [`get_me`] afterwards (see [`load_session`]).
pub async fn get_session() -> Result<SessionInfo, ApiError> {
    fetch_json::<SessionInfo>("GET", &format!("{API_BASE}/auth/session"), None).await
}

/// The signed-in user (typed profile); 401 when anonymous. Used as
/// the session check.
pub async fn get_me() -> Result<UserProfile, ApiError> {
    let response = fetch_json::<UserResponse>("GET", &format!("{API_BASE}/me"), None).await?;
    Ok(response.user)
}

/// Session check for the app shell: validate the session
/// (`GET /api/v1/auth/session`), then fetch the typed profile from
/// `/me` (the session response still carries the legacy profile with
/// the opaque blob — see the module docs).
pub async fn load_session() -> Result<UserProfile, ApiError> {
    get_session().await?;
    get_me().await
}

/// Apply the server locale/theme from a typed profile to the app
/// (STARTUP-LOAD, Phase 1 item 1.2 / decision D-05): the server values
/// are the source of truth and overwrite the localStorage fallback
/// the app started with (the `set_*` calls persist them locally too).
/// Absent values leave the local choice alone. The signals are
/// passed in (captured at the component root) because a spawned
/// future has no reactive context to call `use_locale`/`use_theme`
/// from. Wasm only: on a host build there is no document to apply to.
#[cfg(target_arch = "wasm32")]
pub fn apply_server_preferences(
    locale_signal: RwSignal<Locale>,
    theme_signal: RwSignal<Theme>,
    user: &UserProfile,
) {
    if let Some(locale) = user.locale.as_deref() {
        crate::i18n::set_locale(locale_signal, crate::i18n::Locale::from_code(locale));
    }
    if let Some(theme) = user.theme.as_deref() {
        crate::theme::set_theme(theme_signal, crate::theme::Theme::parse_stored(theme));
    }
}

/// No-op on non-wasm targets (host clippy / tests have no document).
#[cfg(not(target_arch = "wasm32"))]
pub fn apply_server_preferences(
    _locale_signal: RwSignal<Locale>,
    _theme_signal: RwSignal<Theme>,
    _user: &UserProfile,
) {
}

/// Typed account settings (`GET /api/v1/settings`, Phase 1 item 1.2).
pub async fn get_settings() -> Result<UserSettings, ApiError> {
    let response =
        fetch_json::<SettingsResponse>("GET", &format!("{API_BASE}/settings"), None).await?;
    Ok(response.settings)
}

/// Save typed account settings (`PATCH /api/v1/settings`, Phase 1
/// item 1.2; doc 02 FR-C1/FR-C6, NFR-I2). Only set fields are sent;
/// omitted fields keep their stored value.
pub async fn update_settings(patch: &SettingsPatch) -> Result<UserSettings, ApiError> {
    let body = serde_json::to_string(patch).map_err(|_| ApiError {
        status: 0,
        code: "generic".to_string(),
        request_id: None,
    })?;
    let response =
        fetch_json::<SettingsResponse>("PATCH", &format!("{API_BASE}/settings"), Some(&body))
            .await?;
    Ok(response.settings)
}

/// Persist a locale/theme change to the server (typed settings),
/// best-effort: the server is the source of truth (decision D-05), so
/// a change made outside the Settings save flow (header quick
/// toggles, settings-page pickers) must reach the server or the next
/// startup-load would overwrite it with the stored value. Failures
/// are swallowed — the local choice still applies immediately, and
/// the next startup-load re-syncs from the server.
pub fn persist_preferences(locale: Option<Locale>, theme: Option<Theme>) {
    let patch = SettingsPatch {
        locale: locale.map(|locale| locale.code().to_string()),
        theme: theme.map(|theme| theme.server_value().to_string()),
        compression_preset: None,
        quota_bytes: None,
    };
    wasm_bindgen_futures::spawn_local(async move {
        let _ = update_settings(&patch).await;
    });
}

/// Typed compression settings (`GET /api/v1/settings/compression`,
/// Phase 1 item 1.2).
pub async fn get_compression_settings() -> Result<CompressionSettings, ApiError> {
    let response =
        fetch_json::<CompressionResponse>("GET", &format!("{API_BASE}/settings/compression"), None)
            .await?;
    Ok(response.compression)
}

/// Save typed compression settings (`PUT /api/v1/settings/compression`,
/// Phase 1 item 1.2). Any subset may be sent; omitted fields keep
/// their stored value and the full resolved settings are returned.
pub async fn update_compression_settings(
    patch: &CompressionPatch,
) -> Result<CompressionSettings, ApiError> {
    let body = serde_json::to_string(patch).map_err(|_| ApiError {
        status: 0,
        code: "generic".to_string(),
        request_id: None,
    })?;
    let response = fetch_json::<CompressionResponse>(
        "PUT",
        &format!("{API_BASE}/settings/compression"),
        Some(&body),
    )
    .await?;
    Ok(response.compression)
}

/// Used-only storage usage (`GET /api/v1/storage/usage`, Phase 1 item
/// 1.3; doc 02 FR-V4). No quota, no total, no plan.
pub async fn get_storage_usage() -> Result<StorageUsage, ApiError> {
    let response =
        fetch_json::<StorageResponse>("GET", &format!("{API_BASE}/storage/usage"), None).await?;
    Ok(response.storage)
}

// ---------------------------------------------------------------------------
// Classifications, playlists, user lookup, avatar, Dashboard
// (review-fix round items 2/7/10/11/13)
// ---------------------------------------------------------------------------

/// Editable content-classification lists, deployment-wide
/// (review-fix round item 2): images and videos each carry their own
/// label list. The lists are data from the server, never hardcoded
/// in the UI.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct ClassificationLists {
    pub images: Vec<String>,
    pub videos: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
struct ClassificationsResponse {
    #[serde(default)]
    images: Vec<String>,
    #[serde(default)]
    videos: Vec<String>,
}

/// Fetch the classification lists (`GET /api/v1/classifications`).
/// The envelope carries them under `data` directly.
pub async fn get_classifications() -> Result<ClassificationLists, ApiError> {
    let response =
        fetch_json::<ClassificationsResponse>("GET", &format!("{API_BASE}/classifications"), None)
            .await?;
    Ok(ClassificationLists {
        images: response.images,
        videos: response.videos,
    })
}

/// Replace both classification lists (`PUT /api/v1/classifications`).
/// Validation (1–20 labels/list, 1–40 chars/label, unique) is
/// enforced server-side (422 `classification.invalid_list`).
pub async fn update_classifications(
    images: &[String],
    videos: &[String],
) -> Result<ClassificationLists, ApiError> {
    let body = serde_json::json!({ "images": images, "videos": videos });
    let response = fetch_json::<ClassificationsResponse>(
        "PUT",
        &format!("{API_BASE}/classifications"),
        Some(&body.to_string()),
    )
    .await?;
    Ok(ClassificationLists {
        images: response.images,
        videos: response.videos,
    })
}

/// Set one file's classification (`PATCH /api/v1/nodes/{id}/classification`).
pub async fn set_node_classification(
    id: &str,
    media: &str,
    classification: &str,
) -> Result<FileItem, ApiError> {
    let body = serde_json::json!({ "media": media, "classification": classification });
    fetch_json::<FileItem>(
        "PATCH",
        &format!("{API_BASE}/nodes/{}/classification", url_encode(id)),
        Some(&body.to_string()),
    )
    .await
}

/// One playlist (`GET/POST /api/v1/playlists`; review-fix round
/// item 7). `files` is populated only by [`get_playlist`].
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub created_at_ms: i64,
    pub file_count: u64,
    #[serde(default)]
    pub files: Vec<FileItem>,
}

/// List the caller's playlists (`GET /api/v1/playlists`).
pub async fn list_playlists() -> Result<Vec<Playlist>, ApiError> {
    fetch_json::<Vec<Playlist>>("GET", &format!("{API_BASE}/playlists"), None).await
}

/// Create a playlist (`POST /api/v1/playlists`, name 1–100 chars).
pub async fn create_playlist(name: &str) -> Result<Playlist, ApiError> {
    let body = serde_json::json!({ "name": name });
    fetch_json::<Playlist>(
        "POST",
        &format!("{API_BASE}/playlists"),
        Some(&body.to_string()),
    )
    .await
}

/// Fetch one playlist with its files in position order
/// (`GET /api/v1/playlists/{id}`).
pub async fn get_playlist(id: &str) -> Result<Playlist, ApiError> {
    fetch_json::<Playlist>(
        "GET",
        &format!("{API_BASE}/playlists/{}", url_encode(id)),
        None,
    )
    .await
}

/// Delete a playlist (`DELETE /api/v1/playlists/{id}`).
pub async fn delete_playlist(id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/playlists/{}", url_encode(id)),
        None,
    )
    .await
}

/// Add an audio file to a playlist (`POST /api/v1/playlists/{id}/files`).
pub async fn add_playlist_file(playlist_id: &str, file_id: &str) -> Result<(), ApiError> {
    let body = serde_json::json!({ "file_id": file_id });
    fetch_empty(
        "POST",
        &format!("{API_BASE}/playlists/{}/files", url_encode(playlist_id)),
        Some(&body.to_string()),
    )
    .await
}

/// Remove a file from a playlist
/// (`DELETE /api/v1/playlists/{id}/files/{file_id}`).
pub async fn remove_playlist_file(playlist_id: &str, file_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/playlists/{}/files/{}",
            url_encode(playlist_id),
            url_encode(file_id)
        ),
        None,
    )
    .await
}

/// One user found by email (`GET /api/v1/users/lookup?email=`,
/// review-fix round item 13). 404 `user.not_found` when no account
/// uses the email.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct LookupUser {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
}

/// Look up a user by email for direct grants (review-fix round
/// item 13). Never enumerates users: one email in, one user or 404.
pub async fn lookup_user_by_email(email: &str) -> Result<LookupUser, ApiError> {
    fetch_json::<LookupUser>(
        "GET",
        &format!("{API_BASE}/users/lookup?email={}", url_encode(email)),
        None,
    )
    .await
}

/// Update the signed-in user's typed profile (`PATCH /api/v1/me`,
/// review-fix round item 10). Only the display name is editable
/// from the Dashboard; `None` leaves it unchanged.
pub async fn update_profile(display_name: Option<&str>) -> Result<UserProfile, ApiError> {
    let body = serde_json::json!({ "display_name": display_name });
    let response =
        fetch_json::<UserResponse>("PATCH", &format!("{API_BASE}/me"), Some(&body.to_string()))
            .await?;
    Ok(response.user)
}

/// Upload the profile picture (`PUT /api/v1/account/avatar`,
/// multipart `avatar`, images only, max 5 MiB — review-fix round
/// item 10). Returns the new `avatar_url` from the response.
pub async fn upload_avatar(file: &web_sys::File) -> Result<String, ApiError> {
    let form = web_sys::FormData::new().map_err(|_| ApiError::network())?;
    form.append_with_blob_and_filename("avatar", file, &file.name())
        .map_err(|_| ApiError::network())?;
    let body: wasm_bindgen::JsValue = form.into();
    let (status, text) = fetch_raw(
        "PUT",
        &format!("{API_BASE}/account/avatar"),
        Some(body),
        None,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, _) = parse_envelope(&text)?;
    let avatar_url = data
        .get("avatar_url")
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .unwrap_or_default();
    Ok(avatar_url)
}

/// Remove the profile picture (`DELETE /api/v1/account/avatar`).
pub async fn delete_avatar() -> Result<(), ApiError> {
    fetch_empty("DELETE", &format!("{API_BASE}/account/avatar"), None).await
}

/// Dashboard statistics (`GET /api/v1/dashboard/stats`, review-fix
/// round item 10). `documents` counts the stored `other` category;
/// `by_category.other` is reserved (`0`).
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct DashboardStats {
    pub storage: DashboardStorage,
    pub counts: DashboardCounts,
    #[serde(default)]
    pub activity_7d: Vec<DashboardActivityDay>,
    #[serde(default)]
    pub recent_uploads: Vec<FileItem>,
}

/// Storage slice of [`DashboardStats`].
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct DashboardStorage {
    pub used_bytes: i64,
    pub total_bytes: i64,
    pub by_category: DashboardByCategory,
}

/// Per-category storage bytes of [`DashboardStats`].
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct DashboardByCategory {
    pub images: i64,
    pub videos: i64,
    pub music: i64,
    pub documents: i64,
    pub other: i64,
}

/// Count slice of [`DashboardStats`].
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct DashboardCounts {
    pub files: i64,
    pub folders: i64,
    pub images: i64,
    pub videos: i64,
    pub music: i64,
    pub documents: i64,
}

/// One day of the 7-day activity series of [`DashboardStats`].
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct DashboardActivityDay {
    pub day: String,
    pub uploads: i64,
    pub downloads: i64,
}

/// Fetch the Dashboard statistics (`GET /api/v1/dashboard/stats`).
pub async fn get_dashboard_stats() -> Result<DashboardStats, ApiError> {
    fetch_json::<DashboardStats>("GET", &format!("{API_BASE}/dashboard/stats"), None).await
}

/// One backup snapshot (`GET /api/v1/system/backup-status`,
/// review-fix round item 11): pre-migration database backups,
/// newest first.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct BackupInfo {
    pub name: String,
    pub size_bytes: u64,
    pub created_at_ms: i64,
}

/// Backup status (`GET /api/v1/system/backup-status`). An empty
/// database reports zero backups, not an error.
#[derive(Debug, Clone, PartialEq, Deserialize, Default)]
#[serde(default)]
pub struct BackupStatus {
    pub backup_count: u64,
    pub last_backup_at_ms: Option<i64>,
    #[serde(default)]
    pub backups: Vec<BackupInfo>,
}

/// Fetch the backup status (`GET /api/v1/system/backup-status`).
pub async fn get_backup_status() -> Result<BackupStatus, ApiError> {
    fetch_json::<BackupStatus>("GET", &format!("{API_BASE}/system/backup-status"), None).await
}

/// Render one activity event from its template key + params (doc 02
/// FR-L1/NFR-I3). Falls back to the raw event type when no locale key
/// exists for it, so a new event type never renders blank.
///
/// The server's `params` carry `file_name` / `actor_label` (see NEED
/// N9), while the locale templates use `{file}` / `{actor}`: the
/// aliases are filled in here, so the rendered text contains the file
/// name and the username exactly once — the timeline row shows no
/// separate actor/file spans (Abdullah's 2026-12-09 feedback,
/// point 10).
pub fn render_activity_event(event: &ActivityEvent, locale: Locale) -> String {
    let key = event
        .key
        .clone()
        .unwrap_or_else(|| format!("activity.{}", event.event_type));
    let mut params: Vec<(String, String)> = event
        .params
        .as_ref()
        .map(|map| {
            map.iter()
                .map(|(name, value)| {
                    let rendered = match value {
                        serde_json::Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    (name.clone(), rendered)
                })
                .collect()
        })
        .unwrap_or_default();
    // Alias the server's param names to the template placeholders.
    if !params.iter().any(|(name, _)| name == "file")
        && let Some((_, file_name)) = params
            .iter()
            .find(|(name, _)| name == "file_name")
            .map(|(name, value)| (name.clone(), value.clone()))
    {
        params.push(("file".to_string(), file_name));
    }
    if !params.iter().any(|(name, _)| name == "actor")
        && let Some((_, actor)) = params
            .iter()
            .find(|(name, _)| name == "actor_label")
            .map(|(name, value)| (name.clone(), value.clone()))
    {
        params.push(("actor".to_string(), actor));
    }
    let refs: Vec<(&str, &str)> = params
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let text = crate::i18n::t_params(&key, locale, &refs);
    if text == key {
        // No locale key for this event type: show the actor (when
        // known), the stable event name and the file snapshot instead
        // of a blank row. Each part appears once; the timeline row
        // adds nothing more.
        let mut parts: Vec<String> = Vec::new();
        if let Some(actor) = &event.actor_label {
            parts.push(actor.clone());
        }
        parts.push(event.event_type.clone());
        if let Some(name) = &event.file_name_snapshot {
            parts.push(name.clone());
        }
        parts.join(" — ")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_scope_list_mirrors_the_server_catalogue() {
        // Regression: the create-key body once hardcoded the invalid
        // `shares:write` scope and Settings-UI creation always failed
        // server validation. The offered list must be exactly the
        // `crates/core/data/api-scopes.json` catalogue, with
        // read+write pre-checked and shares/uploads opt-in.
        let scopes: Vec<&str> = crate::constants::API_KEY_SCOPES
            .iter()
            .map(|(scope, _, _)| *scope)
            .collect();
        assert_eq!(
            scopes,
            [
                "files:read",
                "files:write",
                "shares:create",
                "uploads:create"
            ]
        );
        let pre_checked: Vec<&str> = crate::constants::API_KEY_SCOPES
            .iter()
            .filter(|(_, _, checked)| *checked)
            .map(|(scope, _, _)| *scope)
            .collect();
        assert_eq!(pre_checked, ["files:read", "files:write"]);
        for (_, label_key, _) in crate::constants::API_KEY_SCOPES {
            assert!(
                label_key.starts_with("settings.api_key_scope_"),
                "scope label must be a locale key: {label_key}"
            );
        }
    }

    #[test]
    fn bulk_trash_outcome_deserializes_per_item_results() {
        let outcome: BulkTrashOutcome = serde_json::from_value(serde_json::json!({
            "results": [
                {"id": "file-1", "kind": "file", "status": "ok", "reason": null},
                {"id": "missing", "kind": "unknown", "status": "failed", "reason": "not_found"},
            ],
            "succeeded": 1,
            "failed": 1,
        }))
        .expect("bulk outcome must parse");
        assert_eq!(outcome.succeeded, 1);
        assert_eq!(outcome.failed, 1);
        assert_eq!(outcome.results[0].status, "ok");
        assert_eq!(outcome.results[1].reason.as_deref(), Some("not_found"));
    }

    #[test]
    fn shared_with_me_item_maps_role_to_capabilities() {
        let viewer = SharedWithMeItem {
            id: "grant-1".to_string(),
            node_id: "file-1".to_string(),
            kind: "file".to_string(),
            name: "photo.jpg".to_string(),
            role: "viewer".to_string(),
            granted_by: "owner-1".to_string(),
            created_at: 1_700_000_000_000,
            category: Some("image".to_string()),
            size_bytes: Some(420),
        };
        let item = viewer.into_file_item();
        assert_eq!(item.id, "file-1");
        assert_eq!(item.size_bytes, 420);
        assert!(item.capabilities.can_download);
        assert!(item.capabilities.can_favorite);
        assert!(!item.capabilities.can_rename);
        assert!(!item.capabilities.can_share);

        let editor = SharedWithMeItem {
            role: "editor".to_string(),
            kind: "folder".to_string(),
            node_id: "folder-1".to_string(),
            ..Default::default()
        };
        let item = editor.into_file_item();
        assert!(item.is_folder());
        assert!(item.capabilities.can_rename);
        assert!(item.capabilities.can_delete);
        assert!(!item.capabilities.can_share);
    }

    #[test]
    fn notification_preferences_round_trip() {
        let prefs: Vec<NotificationPreference> = serde_json::from_value(serde_json::json!([
            {"kind": "comment.reply", "enabled": true},
            {"kind": "share.granted", "enabled": false},
        ]))
        .expect("preferences must parse");
        assert_eq!(prefs.len(), 2);
        assert!(!prefs[1].enabled);
        let body = serde_json::json!({ "preferences": prefs });
        assert_eq!(body["preferences"][1]["kind"], "share.granted");
    }

    #[test]
    fn classification_lists_and_dashboard_stats_deserialize() {
        let lists: ClassificationLists = serde_json::from_value(serde_json::json!({
            "images": ["Photos", "Screenshots", "Wallpapers", "Designs", "Others"],
            "videos": ["Movies", "Clips", "Recordings", "Other"],
        }))
        .expect("classification lists must parse");
        assert_eq!(lists.images.len(), 5);
        assert_eq!(lists.videos[3], "Other");

        let stats: DashboardStats = serde_json::from_value(serde_json::json!({
            "storage": {
                "used_bytes": 100,
                "total_bytes": 200,
                "by_category": {
                    "images": 40,
                    "videos": 30,
                    "music": 20,
                    "documents": 10,
                    "other": 0
                }
            },
            "counts": {
                "files": 4,
                "folders": 1,
                "images": 1,
                "videos": 1,
                "music": 1,
                "documents": 1
            },
            "activity_7d": [{ "day": "2026-12-10", "uploads": 2, "downloads": 1 }],
            "recent_uploads": [],
        }))
        .expect("dashboard stats must parse");
        assert_eq!(stats.storage.by_category.images, 40);
        assert_eq!(stats.activity_7d[0].uploads, 2);

        // A file DTO with a pending thumbnail and a classification
        // parses, and the hold-out helpers agree with the status.
        let file: FileItem = serde_json::from_value(serde_json::json!({
            "id": "f1",
            "name": "photo.jpg",
            "kind": "file",
            "category": "image",
            "thumbnail_status": "pending",
            "classification": "Photos",
            "genre": null,
        }))
        .expect("file item must parse");
        assert!(file.thumbnail_pending());
        assert!(!file.thumbnail_failed());
        assert_eq!(file.classification.as_deref(), Some("Photos"));
    }

    #[test]
    fn comment_view_carries_author_name_and_unread_flag() {
        let view: ServerCommentView = serde_json::from_value(serde_json::json!({
            "id": "c1",
            "file_id": "f1",
            "parent_comment_id": null,
            "author_id": "u1",
            "author_name": "Abdullah",
            "author_avatar_url": "/api/v1/users/u1/avatar",
            "is_unread": true,
            "body": "hello",
            "resolved": false,
            "resolved_at": null,
            "edited_at": null,
            "deleted": false,
            "created_at": 1_700_000_000_000i64,
            "updated_at": 1_700_000_000_000i64,
        }))
        .expect("comment view must parse");
        let comment = Comment::from(view);
        assert_eq!(comment.author_name.as_deref(), Some("Abdullah"));
        assert_eq!(comment.author_label.as_deref(), Some("Abdullah"));
        assert!(comment.is_unread);
    }
}

// ---------------------------------------------------------------------------
// Libraries, profiles & follows (Stage 2)
// ---------------------------------------------------------------------------

/// One library (`GET /api/v1/libraries`), with the caller's context.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LibraryItem {
    pub id: String,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub membership_policy: String,
    #[serde(default)]
    pub owner_name: String,
    #[serde(default)]
    pub owner_avatar_url: Option<String>,
    #[serde(default)]
    pub member_count: i64,
    #[serde(default)]
    pub follower_count: i64,
    #[serde(default)]
    pub is_following: bool,
    #[serde(default)]
    pub section_count: i64,
    #[serde(default)]
    pub content_count: i64,
    #[serde(default)]
    pub is_member: bool,
    #[serde(default)]
    pub is_owner: bool,
    #[serde(default)]
    pub is_responsible_whole: bool,
    /// Sections the caller is responsible for (empty when whole;
    /// the backend has always returned this, UI-3 renders it).
    #[serde(default)]
    pub responsible_section_ids: Vec<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub join_request_status: Option<String>,
    #[serde(default)]
    pub has_pending_invitation: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// One library section.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LibrarySectionItem {
    pub id: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub content_count: i64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// One content reference inside a library.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LibraryContentItem {
    pub id: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub section_id: Option<String>,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub node_name: String,
    /// Owner of the referenced node (the library never owns it).
    #[serde(default)]
    pub node_owner_id: String,
    #[serde(default)]
    pub sharing_mode: String,
    #[serde(default)]
    pub added_by: String,
    #[serde(default)]
    pub created_at: i64,
}

/// A user's public profile (`GET /api/v1/users/{id}/profile`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct PublicProfileItem {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub website: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub follower_count: i64,
    #[serde(default)]
    pub following_count: i64,
    #[serde(default)]
    pub library_count: i64,
    #[serde(default)]
    pub is_following: bool,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default)]
    pub created_at: i64,
}

/// List libraries visible to the caller. `query` is the backend's
/// name/description substring search (`q`); `mine` restricts to
/// memberships. The endpoint takes `limit` only (no cursor), so
/// this returns the newest 100 matches exactly as ordered.
pub async fn list_libraries(query: Option<&str>, mine: bool) -> Result<Vec<LibraryItem>, ApiError> {
    let mut url = format!("{API_BASE}/libraries?limit=100");
    if let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) {
        url.push_str(&format!("&q={}", url_encode(query)));
    }
    if mine {
        url.push_str("&mine=true");
    }
    let response: ListResponse<LibraryItem> = fetch_page("GET", &url, None).await?;
    Ok(response.items)
}

/// Create a library. `visibility` is `public` | `members`;
/// `membership_policy` is `open` | `approval` | `invitation`
/// (the backend validates both).
pub async fn create_library(
    name: &str,
    description: &str,
    visibility: &str,
    membership_policy: &str,
) -> Result<LibraryItem, ApiError> {
    let body = serde_json::json!({
        "name": name,
        "description": description,
        "visibility": visibility,
        "membership_policy": membership_policy,
    })
    .to_string();
    fetch_json("POST", &format!("{API_BASE}/libraries"), Some(&body)).await
}

/// Update library settings (owner/admin; the server enforces it).
pub async fn update_library(
    id: &str,
    name: &str,
    description: &str,
    visibility: &str,
    membership_policy: &str,
) -> Result<LibraryItem, ApiError> {
    let body = serde_json::json!({
        "name": name,
        "description": description,
        "visibility": visibility,
        "membership_policy": membership_policy,
    })
    .to_string();
    fetch_json(
        "PATCH",
        &format!("{API_BASE}/libraries/{}", url_encode(id)),
        Some(&body),
    )
    .await
}

/// Delete a library (owner/admin). Referenced originals are never
/// touched; only references/sections/memberships cascade away.
pub async fn delete_library(id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/libraries/{}", url_encode(id)),
        None,
    )
    .await
}

pub async fn get_library(id: &str) -> Result<LibraryItem, ApiError> {
    fetch_json(
        "GET",
        &format!("{API_BASE}/libraries/{}", url_encode(id)),
        None,
    )
    .await
}

pub async fn join_library(id: &str) -> Result<LibraryItem, ApiError> {
    fetch_json(
        "POST",
        &format!("{API_BASE}/libraries/{}/join", url_encode(id)),
        None,
    )
    .await
}

pub async fn leave_library(id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "POST",
        &format!("{API_BASE}/libraries/{}/leave", url_encode(id)),
        None,
    )
    .await
}

pub async fn list_library_sections(id: &str) -> Result<Vec<LibrarySectionItem>, ApiError> {
    Ok(list_library_sections_page(id, None).await?.items)
}

/// One cursor page of library sections (Wave 3, §2.18).
pub async fn list_library_sections_page(
    id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<LibrarySectionItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/libraries/{}/sections?{}",
            url_encode(id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

/// Create a section (owner/admin/whole-library responsible).
/// Sections are one level only; there are no nested sections.
pub async fn create_library_section(
    id: &str,
    name: &str,
    description: &str,
) -> Result<LibrarySectionItem, ApiError> {
    let body = serde_json::json!({ "name": name, "description": description }).to_string();
    fetch_json(
        "POST",
        &format!("{API_BASE}/libraries/{}/sections", url_encode(id)),
        Some(&body),
    )
    .await
}

/// Rename/redescribe a section (owner/admin/whole-library
/// responsible, or that section's responsible).
pub async fn update_library_section(
    id: &str,
    section_id: &str,
    name: &str,
    description: &str,
) -> Result<LibrarySectionItem, ApiError> {
    let body = serde_json::json!({ "name": name, "description": description }).to_string();
    fetch_json(
        "PATCH",
        &format!(
            "{API_BASE}/libraries/{}/sections/{}",
            url_encode(id),
            url_encode(section_id)
        ),
        Some(&body),
    )
    .await
}

/// Delete a section (owner/admin/whole-library responsible). Its
/// references become unsectioned; nothing else is deleted.
pub async fn delete_library_section(id: &str, section_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/libraries/{}/sections/{}",
            url_encode(id),
            url_encode(section_id)
        ),
        None,
    )
    .await
}

/// List responsible assignments of a viewable library.
pub async fn list_responsibilities(id: &str) -> Result<Vec<ResponsibilityItem>, ApiError> {
    Ok(list_responsibilities_page(id, None).await?.items)
}

/// One cursor page of library responsibilities (Wave 3, §2.18).
pub async fn list_responsibilities_page(
    id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<ResponsibilityItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/libraries/{}/responsibilities?{}",
            url_encode(id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

/// Assign a responsible (owner/admin). `section_id: None` scopes
/// the assignment to the whole library. The assignee becomes a
/// member if they are not one yet (server rule).
pub async fn assign_responsible(
    id: &str,
    user_id: &str,
    section_id: Option<&str>,
) -> Result<ResponsibilityItem, ApiError> {
    let body = serde_json::json!({ "user_id": user_id, "section_id": section_id }).to_string();
    fetch_json(
        "POST",
        &format!("{API_BASE}/libraries/{}/responsibilities", url_encode(id)),
        Some(&body),
    )
    .await
}

/// Remove a responsible assignment (owner/admin). Membership is
/// kept; only the responsibility ends.
pub async fn remove_responsible(id: &str, responsibility_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/libraries/{}/responsibilities/{}",
            url_encode(id),
            url_encode(responsibility_id)
        ),
        None,
    )
    .await
}

/// List readable content references. `section_filter` is `None`
/// for all content, `Some("none")` for the unsectioned area, or a
/// section id. References the caller cannot read are omitted by
/// the server entirely (no metadata leakage).
pub async fn list_library_content(
    id: &str,
    section_filter: Option<&str>,
) -> Result<Vec<LibraryContentItem>, ApiError> {
    Ok(list_library_content_page(id, section_filter, None)
        .await?
        .items)
}

/// One cursor page of library content (Wave 3, §2.18).
pub async fn list_library_content_page(
    id: &str,
    section_filter: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<LibraryContentItem>, ApiError> {
    let mut url = format!(
        "{API_BASE}/libraries/{}/content?{}",
        url_encode(id),
        page_query(page_token)
    );
    if let Some(section) = section_filter {
        url.push_str(&format!("&section_id={}", url_encode(section)));
    }
    fetch_page("GET", &url, None).await
}

/// Reference an existing file/folder from a library. The library
/// never owns the node. Server rules: caller must be a member;
/// Private/blocked/trashed nodes are rejected; a Selected node
/// may only be added by its owner (referencing grants members
/// Read); a Public node by its owner or a scope manager.
pub async fn add_library_content(
    id: &str,
    node_kind: &str,
    node_id: &str,
    section_id: Option<&str>,
) -> Result<LibraryContentItem, ApiError> {
    let body = serde_json::json!({
        "node_kind": node_kind,
        "node_id": node_id,
        "section_id": section_id,
    })
    .to_string();
    fetch_json(
        "POST",
        &format!("{API_BASE}/libraries/{}/content", url_encode(id)),
        Some(&body),
    )
    .await
}

/// Remove a content reference (node owner, library owner, scope
/// responsible, or admin). The original is untouched.
pub async fn remove_library_content(id: &str, reference_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/libraries/{}/content/{}",
            url_encode(id),
            url_encode(reference_id)
        ),
        None,
    )
    .await
}

/// Remove a member (owner/admin; the owner cannot be removed).
/// Derived access ends immediately.
pub async fn remove_library_member(id: &str, user_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/libraries/{}/members/{}",
            url_encode(id),
            url_encode(user_id)
        ),
        None,
    )
    .await
}

/// Update own bio/website (`PATCH /me/profile`; the server
/// validates the website as http(s) or empty). Returns the
/// updated public profile.
pub async fn update_my_profile(bio: &str, website: &str) -> Result<PublicProfileItem, ApiError> {
    let body = serde_json::json!({ "bio": bio, "website": website }).to_string();
    fetch_json("PATCH", &format!("{API_BASE}/me/profile"), Some(&body)).await
}

pub async fn get_public_profile(user_id: &str) -> Result<PublicProfileItem, ApiError> {
    fetch_json(
        "GET",
        &format!("{API_BASE}/users/{}/profile", url_encode(user_id)),
        None,
    )
    .await
}

/// Follow a `user` / `library` / `file` target. Idempotent.
pub async fn follow_target(kind: &str, target_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "PUT",
        &format!(
            "{API_BASE}/follows/{}/{}",
            url_encode(kind),
            url_encode(target_id)
        ),
        None,
    )
    .await
}

/// Unfollow a target. Idempotent.
pub async fn unfollow_target(kind: &str, target_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/follows/{}/{}",
            url_encode(kind),
            url_encode(target_id)
        ),
        None,
    )
    .await
}

// ---------------------------------------------------------------------------
// Feed, unified search & discovery (Stage 3)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ActorSummaryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LibrarySummaryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub member_count: i64,
    #[serde(default)]
    pub is_member: bool,
    #[serde(default)]
    pub is_following: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub owner_name: String,
    #[serde(default)]
    pub owner_avatar_url: Option<String>,
    #[serde(default)]
    pub follower_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct NodeSummaryItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub sharing_mode: String,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<i64>,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub owner_name: String,
    #[serde(default)]
    pub owner_avatar_url: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub thumbnail_status: Option<String>,
    #[serde(default)]
    pub page_count: Option<i64>,
    #[serde(default)]
    pub is_following: bool,
    #[serde(default)]
    pub follower_count: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct AttachmentItem {
    #[serde(default)]
    pub file_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub sharing_mode: String,
    #[serde(default)]
    pub owner_id: String,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub size_bytes: Option<i64>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub thumbnail_status: String,
    #[serde(default)]
    pub page_count: Option<i64>,
    /// Attachable-discovery only.
    #[serde(default)]
    pub is_own: bool,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct PostSummaryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentItem>,
    /// `file` | `folder` | `library` | null (standalone post).
    #[serde(default)]
    pub node_kind: Option<String>,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub comment_count: i64,
    #[serde(default)]
    pub reaction_count: i64,
    #[serde(default)]
    pub my_reaction: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LiveSummaryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub host_id: String,
    #[serde(default)]
    pub host_name: String,
    #[serde(default)]
    pub host_avatar_url: Option<String>,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub viewer_count: i64,
    #[serde(default)]
    pub scheduled_at: Option<i64>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub join_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DebateSummaryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub creator_id: String,
    #[serde(default)]
    pub creator_name: String,
    #[serde(default)]
    pub creator_avatar_url: Option<String>,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub participant_count: i64,
    #[serde(default)]
    pub argument_count: i64,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ContributionSummaryItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub original_author: String,
    #[serde(default)]
    pub created_at: i64,
}

/// One feed card (`GET /api/v1/feed/*`, walls).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct FeedItem {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub activity_type: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub actor: ActorSummaryItem,
    #[serde(default)]
    pub library: Option<LibrarySummaryItem>,
    #[serde(default)]
    pub post: Option<PostSummaryItem>,
    #[serde(default)]
    pub live: Option<LiveSummaryItem>,
    #[serde(default)]
    pub debate: Option<DebateSummaryItem>,
    #[serde(default)]
    pub contribution: Option<ContributionSummaryItem>,
    #[serde(default)]
    pub node: Option<NodeSummaryItem>,
    #[serde(default)]
    pub target_user: Option<ActorSummaryItem>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FeedPageResponse {
    #[serde(default)]
    pub items: Vec<FeedItem>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

/// Fetch one feed page. `wall` is `discover` or `following`.
pub async fn fetch_feed(
    wall: &str,
    category: &str,
    cursor: Option<&str>,
) -> Result<FeedPageResponse, ApiError> {
    let mut url = format!(
        "{API_BASE}/feed/{}?category={}&limit=20",
        url_encode(wall),
        url_encode(category)
    );
    if let Some(cursor) = cursor {
        url.push_str(&format!("&cursor={}", url_encode(cursor)));
    }
    fetch_json("GET", &url, None).await
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct SuggestedPersonItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub bio: String,
    #[serde(default)]
    pub follower_count: i64,
    #[serde(default)]
    pub is_following: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiscoveryResponse {
    #[serde(default)]
    pub recommended_libraries: Vec<LibrarySummaryItem>,
    #[serde(default)]
    pub trending_files: Vec<NodeSummaryItem>,
    #[serde(default)]
    pub suggested_people: Vec<SuggestedPersonItem>,
    #[serde(default)]
    pub live_now: Vec<LiveSummaryItem>,
    #[serde(default)]
    pub active_debates: Vec<DebateSummaryItem>,
}

pub async fn fetch_discovery() -> Result<DiscoveryResponse, ApiError> {
    fetch_json("GET", &format!("{API_BASE}/discovery?limit=5"), None).await
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct UnifiedHitItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub library: Option<LibrarySummaryItem>,
    #[serde(default)]
    pub node: Option<NodeSummaryItem>,
    #[serde(default)]
    pub actor: Option<ActorSummaryItem>,
    #[serde(default)]
    pub post: Option<PostSummaryItem>,
    #[serde(default)]
    pub live: Option<LiveSummaryItem>,
    #[serde(default)]
    pub debate: Option<DebateSummaryItem>,
    #[serde(default)]
    pub contribution: Option<ContributionSummaryItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UnifiedSearchResponse {
    #[serde(default)]
    pub items: Vec<UnifiedHitItem>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

pub async fn unified_search(
    query: &str,
    ty: &str,
    cursor: Option<&str>,
) -> Result<UnifiedSearchResponse, ApiError> {
    let mut url = format!(
        "{API_BASE}/search/unified?q={}&type={}&limit=20",
        url_encode(query),
        url_encode(ty)
    );
    if let Some(cursor) = cursor {
        url.push_str(&format!("&cursor={}", url_encode(cursor)));
    }
    fetch_json("GET", &url, None).await
}

// ---------------------------------------------------------------------------
// Trust & contributions (Stage 4)
// ---------------------------------------------------------------------------

/// Block a user (mutual invisibility + interaction denial).
pub async fn block_user(user_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "POST",
        &format!("{API_BASE}/users/{}/block", url_encode(user_id)),
        None,
    )
    .await
}

/// Unblock a user previously blocked by the caller.
pub async fn unblock_user(user_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/users/{}/block", url_encode(user_id)),
        None,
    )
    .await
}

/// Users the caller has blocked. The profile DTO carries no
/// block state, so this list is how the UI knows a profile is
/// blocked (and can offer unblock).
pub async fn list_my_blocks() -> Result<Vec<BlockedUserItem>, ApiError> {
    Ok(list_my_blocks_page(None).await?.items)
}

/// One cursor page of blocked users (Wave 3, §2.18).
pub async fn list_my_blocks_page(
    page_token: Option<&str>,
) -> Result<ListResponse<BlockedUserItem>, ApiError> {
    fetch_page(
        "GET",
        &format!("{API_BASE}/me/blocks?{}", page_query(page_token)),
        None,
    )
    .await
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ContributionItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub original_author: String,
    #[serde(default)]
    pub source_note: String,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    #[serde(default)]
    pub attachment: Option<AttachmentItem>,
    #[serde(default)]
    pub version_id: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub is_author: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Contributions associated with one node/library.
pub async fn fetch_contributions(
    node_kind: &str,
    node_id: &str,
) -> Result<Vec<ContributionItem>, ApiError> {
    let response: ListResponse<ContributionItem> = fetch_page(
        "GET",
        &format!(
            "{API_BASE}/contributions?node_kind={}&node_id={}&limit=50",
            url_encode(node_kind),
            url_encode(node_id)
        ),
        None,
    )
    .await?;
    Ok(response.items)
}

// ---------------------------------------------------------------------------
// Gap closure: posts composer, walls, followers, library workflow,
// rights declarations
// ---------------------------------------------------------------------------

/// Create a post (standalone, or associated with a file/folder/
/// library), optionally attaching owned/public files.
pub async fn create_post(
    body: &str,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    attachment_file_ids: &[String],
) -> Result<PostDetailItem, ApiError> {
    let payload = serde_json::json!({
        "body": body,
        "node_kind": node_kind,
        "node_id": node_id,
        "attachment_file_ids": attachment_file_ids,
    });
    fetch_json_idempotent(
        "POST",
        &format!("{API_BASE}/posts"),
        Some(&payload.to_string()),
    )
    .await
}

// ---------------------------------------------------------------------------
// Post details, post comments & reactions (Phase UI-2)
//
// Typed wrappers for the existing `routes/posts.rs` endpoints.
// Post comments are their own resource (`/posts/{id}/comments`,
// `/post-comments/{id}`) and are never mixed with file comments
// (`/files/{id}/comments`, `list_comments` above). Errors surface
// through `ApiError` (stable code -> locale text); raw server
// messages are never rendered.
// ---------------------------------------------------------------------------

/// Reaction totals for one kind (`like` | `love` | `insightful`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ReactionCountItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub count: i64,
}

impl ReactionCountItem {
    /// Total reactions across kinds.
    pub fn total(reactions: &[ReactionCountItem]) -> i64 {
        reactions.iter().map(|reaction| reaction.count).sum()
    }
}

/// One post in full (`GET /posts/{id}`, also the create/update
/// response): the feed summary plus the per-kind reaction
/// breakdown and the association (`node_kind`/`node_id`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct PostDetailItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub body: String,
    /// `file` | `folder` | `library` | null (standalone).
    #[serde(default)]
    pub node_kind: Option<String>,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub attachments: Vec<AttachmentItem>,
    #[serde(default)]
    pub comment_count: i64,
    #[serde(default)]
    pub reactions: Vec<ReactionCountItem>,
    #[serde(default)]
    pub my_reaction: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// One comment on a post (one reply level via
/// `parent_comment_id`, mirroring the backend).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct PostCommentItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub post_id: String,
    #[serde(default)]
    pub parent_comment_id: Option<String>,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub edited_at: Option<i64>,
    #[serde(default)]
    pub reactions: Vec<ReactionCountItem>,
    #[serde(default)]
    pub my_reaction: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Reaction state after a set/remove: the full per-kind breakdown
/// plus the caller's own reaction (`None` after removal).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ReactionStateItem {
    #[serde(default)]
    pub reactions: Vec<ReactionCountItem>,
    #[serde(default)]
    pub my_reaction: Option<String>,
}

/// Fetch one post the caller may see (`GET /posts/{id}`).
/// Invisible posts answer `not_found`, like every post endpoint.
pub async fn get_post(post_id: &str) -> Result<PostDetailItem, ApiError> {
    fetch_json(
        "GET",
        &format!("{API_BASE}/posts/{}", url_encode(post_id)),
        None,
    )
    .await
}

/// Add a comment (or a one-level reply) to a post.
pub async fn create_post_comment(
    post_id: &str,
    body: &str,
    parent_comment_id: Option<&str>,
) -> Result<PostCommentItem, ApiError> {
    let payload = serde_json::json!({
        "body": body,
        "parent_comment_id": parent_comment_id,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/posts/{}/comments", url_encode(post_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Edit one of the caller's post comments (server enforces
/// authorship).
pub async fn update_post_comment(
    comment_id: &str,
    body: &str,
) -> Result<PostCommentItem, ApiError> {
    let payload = serde_json::json!({ "body": body });
    fetch_json(
        "PATCH",
        &format!("{API_BASE}/post-comments/{}", url_encode(comment_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Delete a post comment (author or admin; server enforces).
pub async fn delete_post_comment(comment_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/post-comments/{}", url_encode(comment_id)),
        None,
    )
    .await
}

/// Set (or replace) the caller's reaction on a target
/// (`post` | `post_comment` | `debate` | `debate_argument`;
/// kind `like` | `love` | `insightful`). One reaction per user
/// per target; the server validates both.
pub async fn set_reaction(
    target_kind: &str,
    target_id: &str,
    kind: &str,
) -> Result<ReactionStateItem, ApiError> {
    let payload = serde_json::json!({ "kind": kind });
    fetch_json(
        "PUT",
        &format!(
            "{API_BASE}/reactions/{}/{}",
            url_encode(target_kind),
            url_encode(target_id)
        ),
        Some(&payload.to_string()),
    )
    .await
}

/// Remove the caller's reaction from a target.
pub async fn remove_reaction(
    target_kind: &str,
    target_id: &str,
) -> Result<ReactionStateItem, ApiError> {
    fetch_json(
        "DELETE",
        &format!(
            "{API_BASE}/reactions/{}/{}",
            url_encode(target_kind),
            url_encode(target_id)
        ),
        None,
    )
    .await
}

/// Fetch a wall page: `path` is `users/{id}/wall` or
/// `libraries/{id}/wall`.
pub async fn fetch_wall(
    path: &str,
    category: &str,
    cursor: Option<&str>,
) -> Result<FeedPageResponse, ApiError> {
    let mut url = format!(
        "{API_BASE}/{path}?category={}&limit=20",
        url_encode(category)
    );
    if let Some(cursor) = cursor {
        url.push_str(&format!("&cursor={}", url_encode(cursor)));
    }
    fetch_json("GET", &url, None).await
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct FollowTargetItem {
    #[serde(default)]
    pub target_kind: String,
    #[serde(default)]
    pub target_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct JoinRequestItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub library_name: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct InvitationItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub library_name: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub invited_by_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LibraryMemberItem {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub joined_at: i64,
    #[serde(default)]
    pub is_owner: bool,
    #[serde(default)]
    pub is_responsible_whole: bool,
    #[serde(default)]
    pub responsible_section_ids: Vec<String>,
}

/// One responsible assignment (`section_id: None` = whole library),
/// `GET /api/v1/libraries/{id}/responsibilities`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ResponsibilityItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub library_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub section_id: Option<String>,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub created_at: i64,
}

/// One blocked user (`GET /api/v1/me/blocks`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct BlockedUserItem {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub blocked_at: i64,
}

pub async fn request_join_library(
    library_id: &str,
    message: &str,
) -> Result<JoinRequestItem, ApiError> {
    let body = serde_json::json!({ "message": message });
    fetch_json(
        "POST",
        &format!(
            "{API_BASE}/libraries/{}/join-requests",
            url_encode(library_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

pub async fn list_join_requests(library_id: &str) -> Result<Vec<JoinRequestItem>, ApiError> {
    Ok(list_join_requests_page(library_id, None).await?.items)
}

/// One cursor page of pending join requests (Wave 3, §2.18).
pub async fn list_join_requests_page(
    library_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<JoinRequestItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/libraries/{}/join-requests?status=pending&{}",
            url_encode(library_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

pub async fn decide_join_request(
    library_id: &str,
    request_id: &str,
    approve: bool,
) -> Result<(), ApiError> {
    let action = if approve { "approve" } else { "reject" };
    fetch_empty(
        "POST",
        &format!(
            "{API_BASE}/libraries/{}/join-requests/{}/{}",
            url_encode(library_id),
            url_encode(request_id),
            action
        ),
        None,
    )
    .await
}

/// Cancel the caller's own pending join request.
pub async fn cancel_join_request(library_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/libraries/{}/join-requests/mine",
            url_encode(library_id)
        ),
        None,
    )
    .await
}

/// The caller's own join requests, newest first.
pub async fn my_join_requests() -> Result<Vec<JoinRequestItem>, ApiError> {
    Ok(my_join_requests_page(None).await?.items)
}

/// One cursor page of own join requests (Wave 3, §2.18).
pub async fn my_join_requests_page(
    page_token: Option<&str>,
) -> Result<ListResponse<JoinRequestItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/me/library-join-requests?{}",
            page_query(page_token)
        ),
        None,
    )
    .await
}

/// Pending invitations issued for a library (managers only).
pub async fn list_library_invitations(library_id: &str) -> Result<Vec<InvitationItem>, ApiError> {
    Ok(list_library_invitations_page(library_id, None).await?.items)
}

/// One cursor page of pending library invitations (Wave 3, §2.18).
pub async fn list_library_invitations_page(
    library_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<InvitationItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/libraries/{}/invitations?status=pending&{}",
            url_encode(library_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

/// Revoke a pending invitation (managers only).
pub async fn revoke_library_invitation(
    library_id: &str,
    invitation_id: &str,
) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/libraries/{}/invitations/{}",
            url_encode(library_id),
            url_encode(invitation_id)
        ),
        None,
    )
    .await
}

pub async fn my_invitations() -> Result<Vec<InvitationItem>, ApiError> {
    Ok(my_invitations_page(None).await?.items)
}

/// One cursor page of own pending invitations (Wave 3, §2.18).
pub async fn my_invitations_page(
    page_token: Option<&str>,
) -> Result<ListResponse<InvitationItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/me/library-invitations?{}",
            page_query(page_token)
        ),
        None,
    )
    .await
}

pub async fn respond_invitation(invitation_id: &str, accept: bool) -> Result<(), ApiError> {
    let action = if accept { "accept" } else { "decline" };
    fetch_empty(
        "POST",
        &format!(
            "{API_BASE}/me/library-invitations/{}/{}",
            url_encode(invitation_id),
            action
        ),
        None,
    )
    .await
}

pub async fn invite_member(library_id: &str, user_id: &str) -> Result<InvitationItem, ApiError> {
    let body = serde_json::json!({ "user_id": user_id });
    fetch_json(
        "POST",
        &format!(
            "{API_BASE}/libraries/{}/invitations",
            url_encode(library_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

pub async fn list_library_members(library_id: &str) -> Result<Vec<LibraryMemberItem>, ApiError> {
    let response: ListResponse<LibraryMemberItem> = fetch_page(
        "GET",
        &format!("{API_BASE}/libraries/{}/members", url_encode(library_id)),
        None,
    )
    .await?;
    Ok(response.items)
}

pub async fn transfer_ownership(library_id: &str, user_id: &str) -> Result<LibraryItem, ApiError> {
    let body = serde_json::json!({ "user_id": user_id });
    fetch_json(
        "POST",
        &format!(
            "{API_BASE}/libraries/{}/transfer-ownership",
            url_encode(library_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

/// Upload a library cover (multipart `cover`, images only).
pub async fn upload_library_cover(
    library_id: &str,
    file: &web_sys::File,
) -> Result<LibraryItem, ApiError> {
    let form = web_sys::FormData::new().map_err(|_| ApiError::network())?;
    form.append_with_blob_and_filename("cover", file, &file.name())
        .map_err(|_| ApiError::network())?;
    let body: wasm_bindgen::JsValue = form.into();
    let (status, text) = fetch_raw(
        "PUT",
        &format!("{API_BASE}/libraries/{}/cover", url_encode(library_id)),
        Some(body),
        None,
    )
    .await?;
    if !(200..300).contains(&status) {
        return Err(error_from_response(status, &text));
    }
    let (data, _) = parse_envelope(&text)?;
    serde_json::from_value(data).map_err(|_| ApiError::network())
}

/// Remove a library's cover image (owner/admin).
pub async fn delete_library_cover(library_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/libraries/{}/cover", url_encode(library_id)),
        None,
    )
    .await
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct RightsItem {
    #[serde(default)]
    pub basis: String,
    #[serde(default)]
    pub original_author: String,
    #[serde(default)]
    pub license_note: String,
    #[serde(default)]
    pub declared_by_name: String,
}

/// Current rights declaration for a node (`None` when undeclared).
pub async fn get_rights(node_kind: &str, node_id: &str) -> Result<Option<RightsItem>, ApiError> {
    #[derive(Debug, Deserialize)]
    struct RightsResponse {
        #[serde(default)]
        declaration: Option<RightsItem>,
    }
    let response: RightsResponse = fetch_json(
        "GET",
        &format!(
            "{API_BASE}/nodes/{}/{}/rights",
            url_encode(node_kind),
            url_encode(node_id)
        ),
        None,
    )
    .await?;
    Ok(response.declaration)
}

pub async fn set_rights(
    node_kind: &str,
    node_id: &str,
    basis: &str,
    original_author: &str,
    license_note: &str,
) -> Result<RightsItem, ApiError> {
    let body = serde_json::json!({
        "basis": basis,
        "original_author": original_author,
        "license_note": license_note,
    });
    fetch_json(
        "PUT",
        &format!(
            "{API_BASE}/nodes/{}/{}/rights",
            url_encode(node_kind),
            url_encode(node_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

// ---------------------------------------------------------------------------
// Live / debate / contribution listings (Phase UI-1, completed UI-5)
//
// Minimal typed list wrappers so the primary navigation destinations
// (`/live`, `/debates`, `/contributions`) are real pages backed by the
// existing list endpoints, not placeholders. Detail and mutation
// wrappers belong to Phase UI-5 (see docs/implementation/ui-audit.md).
// The list endpoints accept `limit` only (no cursor), so these return
// the first page exactly as the server orders it; visibility is
// re-evaluated server-side on every read.
// ---------------------------------------------------------------------------

/// One live session (`GET /api/v1/live-sessions`). Transport is the
/// external-join-URL seam only: `transport_kind` is `none` or
/// `external`, and `join_url` is present only for viewers who may see
/// the session. Nothing here implies in-platform streaming.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LiveSessionItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub host_id: String,
    #[serde(default)]
    pub host_name: String,
    #[serde(default)]
    pub host_avatar_url: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    /// `scheduled` | `live` | `ended` | `cancelled`.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub scheduled_at: Option<i64>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub ended_at: Option<i64>,
    #[serde(default)]
    pub transport_kind: String,
    #[serde(default)]
    pub join_url: Option<String>,
    /// Presented page/portion range (presentation metadata only;
    /// never an access grant).
    #[serde(default)]
    pub presented_from: Option<i64>,
    #[serde(default)]
    pub presented_to: Option<i64>,
    #[serde(default)]
    pub viewer_count: i64,
    #[serde(default)]
    pub is_host: bool,
    #[serde(default)]
    pub is_participant: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Create a live session around a node (Phase UI-4 entry point;
/// detail/host controls are Phase UI-5). Transport stays `none`:
/// no join URL is invented here, and nothing implies in-platform
/// streaming. The server enforces who may host around the node.
pub async fn create_live_session(
    node_kind: &str,
    node_id: &str,
    title: &str,
    description: &str,
) -> Result<LiveSessionItem, ApiError> {
    let payload = serde_json::json!({
        "title": title,
        "description": description,
        "node_kind": node_kind,
        "node_id": node_id,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/live-sessions"),
        Some(&payload.to_string()),
    )
    .await
}

/// One debate (`GET /api/v1/debates`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DebateItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub creator_id: String,
    #[serde(default)]
    pub creator_name: String,
    #[serde(default)]
    pub creator_avatar_url: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub node_kind: String,
    #[serde(default)]
    pub node_id: String,
    /// `open` | `closed`.
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub sides: Vec<DebateSideItem>,
    #[serde(default)]
    pub participant_count: i64,
    #[serde(default)]
    pub argument_count: i64,
    #[serde(default)]
    pub is_creator: bool,
    #[serde(default)]
    pub is_participant: bool,
    #[serde(default)]
    pub my_side_id: Option<String>,
    #[serde(default)]
    pub reactions: Vec<ReactionCountItem>,
    #[serde(default)]
    pub my_reaction: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// One structured position in a debate.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DebateSideItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub participant_count: i64,
}

/// Create an open debate around a node (Phase UI-4 entry point;
/// sides/arguments/detail are Phase UI-5). The server enforces
/// who may start a debate around the node.
pub async fn create_debate(
    node_kind: &str,
    node_id: &str,
    title: &str,
    description: &str,
) -> Result<DebateItem, ApiError> {
    let payload = serde_json::json!({
        "title": title,
        "description": description,
        "node_kind": node_kind,
        "node_id": node_id,
        "sides": [],
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/debates"),
        Some(&payload.to_string()),
    )
    .await
}

// ---------------------------------------------------------------------------
// Content-centric experiences (Phase UI-4)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Live, debates, contributions detail workflows (Phase UI-5)
//
// Typed wrappers for the existing `routes/live.rs`,
// `routes/debates.rs` and `routes/contributions.rs` endpoints only.
// Authorization is the server's: invisible records answer
// `not_found`, host/creator/author-or-admin mutations answer
// `forbidden` for everyone else, and the UI renders controls from
// the returned `is_host` / `is_creator` / `is_author` flags plus the
// session role for admins. List endpoints take `limit` only (no
// cursor — documented contract gap), so lists return the newest 50
// exactly as ordered.
// ---------------------------------------------------------------------------

/// One live session the caller may see (`GET /live-sessions/{id}`).
pub async fn get_live_session(session_id: &str) -> Result<LiveSessionItem, ApiError> {
    fetch_json(
        "GET",
        &format!("{API_BASE}/live-sessions/{}", url_encode(session_id)),
        None,
    )
    .await
}

/// Create a live session with the full backend contract: optional
/// schedule, optional external transport (https join URL — the
/// only transport that exists; nothing streams in-platform) and an
/// optional presented page/portion range.
#[allow(clippy::too_many_arguments)]
pub async fn create_live_session_full(
    node_kind: &str,
    node_id: &str,
    title: &str,
    description: &str,
    scheduled_at: Option<i64>,
    join_url: Option<&str>,
    presented_from: Option<i64>,
    presented_to: Option<i64>,
) -> Result<LiveSessionItem, ApiError> {
    let payload = serde_json::json!({
        "title": title,
        "description": description,
        "node_kind": node_kind,
        "node_id": node_id,
        "scheduled_at": scheduled_at,
        "transport_kind": if join_url.is_some() { "external" } else { "none" },
        "join_url": join_url,
        "presented_from": presented_from,
        "presented_to": presented_to,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/live-sessions"),
        Some(&payload.to_string()),
    )
    .await
}

/// Update a scheduled session (host/admin; the server enforces
/// both). Tri-state PATCH (B-12): `None` is sent as explicit null
/// and clears `scheduled_at`, the presented range and `join_url`
/// (clearing `join_url` downgrades the transport to `none`).
#[allow(clippy::too_many_arguments)]
pub async fn update_live_session(
    session_id: &str,
    title: &str,
    description: &str,
    scheduled_at: Option<i64>,
    join_url: Option<&str>,
    presented_from: Option<i64>,
    presented_to: Option<i64>,
) -> Result<LiveSessionItem, ApiError> {
    let payload = serde_json::json!({
        "title": title,
        "description": description,
        "scheduled_at": scheduled_at,
        "transport_kind": if join_url.is_some() { "external" } else { "none" },
        "join_url": join_url,
        "presented_from": presented_from,
        "presented_to": presented_to,
    });
    fetch_json(
        "PATCH",
        &format!("{API_BASE}/live-sessions/{}", url_encode(session_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Lifecycle transition: `start` (scheduled→live), `end`
/// (live→ended) or `cancel` (scheduled→cancelled). Host/admin
/// only; the server validates the current state.
pub async fn transition_live_session(
    session_id: &str,
    action: &str,
) -> Result<LiveSessionItem, ApiError> {
    fetch_json(
        "POST",
        &format!(
            "{API_BASE}/live-sessions/{}/{}",
            url_encode(session_id),
            url_encode(action)
        ),
        None,
    )
    .await
}

/// Delete a session (host/admin; soft-delete server-side).
pub async fn delete_live_session(session_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/live-sessions/{}", url_encode(session_id)),
        None,
    )
    .await
}

/// Join a scheduled or live session as a viewer (idempotent;
/// grants no content access).
pub async fn join_live_session(session_id: &str) -> Result<LiveSessionItem, ApiError> {
    fetch_json(
        "POST",
        &format!("{API_BASE}/live-sessions/{}/join", url_encode(session_id)),
        None,
    )
    .await
}

/// Leave a session (the host ends it instead; server enforces).
pub async fn leave_live_session(session_id: &str) -> Result<LiveSessionItem, ApiError> {
    fetch_json(
        "POST",
        &format!("{API_BASE}/live-sessions/{}/leave", url_encode(session_id)),
        None,
    )
    .await
}

/// One session discussion message.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct LiveMessageItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: i64,
}

/// Post a session message (live sessions, current participants
/// only — the server enforces both).
pub async fn create_live_message(
    session_id: &str,
    body: &str,
) -> Result<LiveMessageItem, ApiError> {
    let payload = serde_json::json!({ "body": body });
    fetch_json(
        "POST",
        &format!(
            "{API_BASE}/live-sessions/{}/messages",
            url_encode(session_id)
        ),
        Some(&payload.to_string()),
    )
    .await
}

/// Delete a session message (author or admin).
pub async fn delete_live_message(session_id: &str, message_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/live-sessions/{}/messages/{}",
            url_encode(session_id),
            url_encode(message_id)
        ),
        None,
    )
    .await
}

/// One debate the caller may see (`GET /debates/{id}`), with
/// sides, reaction breakdown and the caller's participation.
pub async fn get_debate(debate_id: &str) -> Result<DebateItem, ApiError> {
    fetch_json(
        "GET",
        &format!("{API_BASE}/debates/{}", url_encode(debate_id)),
        None,
    )
    .await
}

/// Create a debate with optional structured sides (empty = open
/// discussion; otherwise 2–6 labels, server-validated).
pub async fn create_debate_full(
    node_kind: &str,
    node_id: &str,
    title: &str,
    description: &str,
    sides: &[String],
) -> Result<DebateItem, ApiError> {
    let payload = serde_json::json!({
        "title": title,
        "description": description,
        "node_kind": node_kind,
        "node_id": node_id,
        "sides": sides,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/debates"),
        Some(&payload.to_string()),
    )
    .await
}

/// Update a debate's title/description (creator/admin; sides are
/// fixed at creation — the PATCH contract has no side editing).
pub async fn update_debate(
    debate_id: &str,
    title: &str,
    description: &str,
) -> Result<DebateItem, ApiError> {
    let payload = serde_json::json!({ "title": title, "description": description });
    fetch_json(
        "PATCH",
        &format!("{API_BASE}/debates/{}", url_encode(debate_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Delete a debate (creator/admin; soft-delete server-side).
pub async fn delete_debate(debate_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/debates/{}", url_encode(debate_id)),
        None,
    )
    .await
}

/// Close or reopen a debate (creator/admin). `action` is `close`
/// or `reopen`.
pub async fn set_debate_status(debate_id: &str, action: &str) -> Result<DebateItem, ApiError> {
    fetch_json(
        "POST",
        &format!(
            "{API_BASE}/debates/{}/{}",
            url_encode(debate_id),
            url_encode(action)
        ),
        None,
    )
    .await
}

/// Join a debate, optionally on a side (rejoining with another
/// side switches affiliation; closed debates refuse).
pub async fn join_debate(debate_id: &str, side_id: Option<&str>) -> Result<DebateItem, ApiError> {
    let payload = serde_json::json!({ "side_id": side_id });
    fetch_json(
        "POST",
        &format!("{API_BASE}/debates/{}/join", url_encode(debate_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Leave a debate (the creator closes it instead).
pub async fn leave_debate(debate_id: &str) -> Result<DebateItem, ApiError> {
    fetch_json(
        "POST",
        &format!("{API_BASE}/debates/{}/leave", url_encode(debate_id)),
        None,
    )
    .await
}

/// One argument in a debate (one reply level via
/// `parent_argument_id`), with its reaction breakdown.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DebateArgumentItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub debate_id: String,
    #[serde(default)]
    pub side_id: Option<String>,
    #[serde(default)]
    pub author_id: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    #[serde(default)]
    pub parent_argument_id: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub reactions: Vec<ReactionCountItem>,
    #[serde(default)]
    pub my_reaction: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Post an argument (open debates only; posting joins the debate
/// implicitly). `parent_argument_id` makes it a one-level reply.
pub async fn create_debate_argument(
    debate_id: &str,
    body: &str,
    side_id: Option<&str>,
    parent_argument_id: Option<&str>,
) -> Result<DebateArgumentItem, ApiError> {
    let payload = serde_json::json!({
        "body": body,
        "side_id": side_id,
        "parent_argument_id": parent_argument_id,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/debates/{}/arguments", url_encode(debate_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Delete an argument (author or admin).
pub async fn delete_debate_argument(debate_id: &str, argument_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!(
            "{API_BASE}/debates/{}/arguments/{}",
            url_encode(debate_id),
            url_encode(argument_id)
        ),
        None,
    )
    .await
}

/// One contribution the caller may see (`GET /contributions/{id}`).
pub async fn get_contribution(contribution_id: &str) -> Result<ContributionItem, ApiError> {
    fetch_json(
        "GET",
        &format!("{API_BASE}/contributions/{}", url_encode(contribution_id)),
        None,
    )
    .await
}

/// Create a contribution around a file/folder/library. The
/// optional attachment is a reference to the contributor's own or
/// a Public file (never a copy, never an ownership transfer); the
/// server enforces that and the association's visibility.
#[allow(clippy::too_many_arguments)]
pub async fn create_contribution(
    kind: &str,
    title: &str,
    body: &str,
    node_kind: &str,
    node_id: &str,
    attachment_file_id: Option<&str>,
    original_author: &str,
    source_note: &str,
) -> Result<ContributionItem, ApiError> {
    let payload = serde_json::json!({
        "kind": kind,
        "title": title,
        "body": body,
        "node_kind": node_kind,
        "node_id": node_id,
        "attachment_file_id": attachment_file_id,
        "original_author": original_author,
        "source_note": source_note,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/contributions"),
        Some(&payload.to_string()),
    )
    .await
}

/// Update a contribution (author/admin, published only). Kind,
/// association and attachment are fixed at creation — the PATCH
/// contract carries title/body/provenance only.
pub async fn update_contribution(
    contribution_id: &str,
    title: &str,
    body: &str,
    original_author: &str,
    source_note: &str,
) -> Result<ContributionItem, ApiError> {
    let payload = serde_json::json!({
        "title": title,
        "body": body,
        "original_author": original_author,
        "source_note": source_note,
    });
    fetch_json(
        "PATCH",
        &format!("{API_BASE}/contributions/{}", url_encode(contribution_id)),
        Some(&payload.to_string()),
    )
    .await
}

/// Delete a contribution (author/admin; soft-delete server-side).
pub async fn delete_contribution(contribution_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/contributions/{}", url_encode(contribution_id)),
        None,
    )
    .await
}

// ---------------------------------------------------------------------------
// Wave 1 contracts: cursor pages, attachable discovery, node libraries
// ---------------------------------------------------------------------------

/// One cursor page of libraries (B-08).
pub async fn list_libraries_page(
    query: Option<&str>,
    mine: bool,
    page_token: Option<&str>,
) -> Result<ListResponse<LibraryItem>, ApiError> {
    let mut url = format!("{API_BASE}/libraries?page_size={PAGE_SIZE_DEFAULT}");
    if let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) {
        url.push_str(&format!("&q={}", url_encode(query)));
    }
    if mine {
        url.push_str("&mine=true");
    }
    if let Some(token) = page_token {
        url.push_str(&format!("&page_token={}", url_encode(token)));
    }
    fetch_page("GET", &url, None).await
}

/// Libraries referencing a node, visible to the caller (B-06).
/// Consumed by the content page in the UI wave.
#[allow(dead_code)]
pub async fn list_node_libraries(
    node_kind: &str,
    node_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<LibrarySummaryItem>, ApiError> {
    let mut url = format!(
        "{API_BASE}/nodes/{}/{}/libraries?page_size={PAGE_SIZE_DEFAULT}",
        url_encode(node_kind),
        url_encode(node_id)
    );
    if let Some(token) = page_token {
        url.push_str(&format!("&page_token={}", url_encode(token)));
    }
    fetch_page("GET", &url, None).await
}

/// Attachable files: own + other users' Public (B-11).
pub async fn list_attachable_files(
    query: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<AttachmentItem>, ApiError> {
    let mut url = format!("{API_BASE}/attachable-files?page_size={PAGE_SIZE_DEFAULT}");
    if let Some(query) = query.map(str::trim).filter(|query| !query.is_empty()) {
        url.push_str(&format!("&q={}", url_encode(query)));
    }
    if let Some(token) = page_token {
        url.push_str(&format!("&page_token={}", url_encode(token)));
    }
    fetch_page("GET", &url, None).await
}

/// One cursor page of posts, optionally node-filtered (related
/// posts include attachment-associated ones, B-10). Consumed by
/// the related-posts load-more in the UI wave.
#[allow(dead_code)]
pub async fn list_posts_page(
    node_kind: Option<&str>,
    node_id: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<PostDetailItem>, ApiError> {
    let mut url = format!("{API_BASE}/posts?page_size={PAGE_SIZE_DEFAULT}");
    if let (Some(kind), Some(id)) = (node_kind, node_id) {
        url.push_str(&format!(
            "&node_kind={}&node_id={}",
            url_encode(kind),
            url_encode(id)
        ));
    }
    if let Some(token) = page_token {
        url.push_str(&format!("&page_token={}", url_encode(token)));
    }
    fetch_page("GET", &url, None).await
}

// ---------------------------------------------------------------------------
// Wave 2: moderation, appeals, copyright intake, cursor pages for
// every Wave-1 paginated social list (load-more wiring, §2.18).
// ---------------------------------------------------------------------------

fn page_query(page_token: Option<&str>) -> String {
    match page_token {
        Some(token) => format!(
            "page_size={}&page_token={}",
            crate::constants::SOCIAL_PAGE_SIZE,
            url_encode(token)
        ),
        None => format!("page_size={}", crate::constants::SOCIAL_PAGE_SIZE),
    }
}

/// One report (`ReportView`): claimant fields are moderation-only
/// and arrive only for the reporter / moderators.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReportItem {
    pub id: String,
    pub reporter_id: String,
    pub reporter_name: String,
    pub target_kind: String,
    pub target_id: String,
    pub category: String,
    pub details: String,
    pub status: String,
    pub resolution_note: String,
    pub claimant_name: Option<String>,
    pub claimant_contact: Option<String>,
    pub original_work: Option<String>,
    pub evidence_url: Option<String>,
    pub created_at: i64,
}

/// One moderation appeal (`AppealView`).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppealItem {
    pub id: String,
    pub appellant_id: String,
    pub appellant_name: String,
    pub appellant_avatar_url: Option<String>,
    pub report_id: Option<String>,
    pub target_kind: String,
    pub target_id: String,
    pub reason: String,
    pub status: String,
    pub decision_note: String,
    pub created_at: i64,
}

/// One recorded moderation action (admin audit trail).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModerationActionItem {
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

/// Structured copyright intake (§2.19). A claim, not proof of
/// legal ownership; contact stays moderation-only server-side.
#[derive(Debug, Clone, Default)]
pub struct CopyrightClaim {
    pub claimant_name: String,
    pub claimant_contact: String,
    pub original_work: String,
    pub evidence_url: String,
}

/// File a report, with structured copyright intake when the
/// category is `copyright`.
pub async fn report_target_full(
    target_kind: &str,
    target_id: &str,
    category: &str,
    details: &str,
    claim: Option<&CopyrightClaim>,
) -> Result<(), ApiError> {
    let mut body = serde_json::json!({
        "target_kind": target_kind,
        "target_id": target_id,
        "category": category,
        "details": details,
    });
    if let Some(claim) = claim {
        body["claimant_name"] = serde_json::json!(claim.claimant_name.trim());
        body["claimant_contact"] = serde_json::json!(claim.claimant_contact.trim());
        body["original_work"] = serde_json::json!(claim.original_work.trim());
        let evidence = claim.evidence_url.trim();
        body["evidence_url"] = if evidence.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::json!(evidence)
        };
    }
    fetch_empty(
        "POST",
        &format!("{API_BASE}/reports"),
        Some(&body.to_string()),
    )
    .await
}

pub async fn list_my_reports_page(
    page_token: Option<&str>,
) -> Result<ListResponse<ReportItem>, ApiError> {
    fetch_page(
        "GET",
        &format!("{API_BASE}/reports/mine?{}", page_query(page_token)),
        None,
    )
    .await
}

/// Admin moderation queue (admin-gated server-side).
pub async fn list_moderation_reports_page(
    status: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<ReportItem>, ApiError> {
    let mut url = format!("{API_BASE}/moderation/reports?{}", page_query(page_token));
    if let Some(status) = status {
        url.push_str(&format!("&status={}", url_encode(status)));
    }
    fetch_page("GET", &url, None).await
}

/// Act on one report: dismiss | restrict | unrestrict | remove |
/// restore | suspend | unsuspend (user targets).
pub async fn act_on_report(report_id: &str, action: &str, note: &str) -> Result<(), ApiError> {
    let body = serde_json::json!({ "action": action, "note": note });
    fetch_empty(
        "POST",
        &format!(
            "{API_BASE}/moderation/reports/{}/action",
            url_encode(report_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

pub async fn suspend_user(user_id: &str, note: &str) -> Result<(), ApiError> {
    let body = serde_json::json!({ "note": note });
    fetch_empty(
        "POST",
        &format!(
            "{API_BASE}/moderation/users/{}/suspend",
            url_encode(user_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

pub async fn unsuspend_user(user_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "POST",
        &format!(
            "{API_BASE}/moderation/users/{}/unsuspend",
            url_encode(user_id)
        ),
        None,
    )
    .await
}

pub async fn create_appeal(
    target_kind: &str,
    target_id: &str,
    reason: &str,
) -> Result<AppealItem, ApiError> {
    let body = serde_json::json!({
        "target_kind": target_kind,
        "target_id": target_id,
        "reason": reason,
    });
    fetch_json(
        "POST",
        &format!("{API_BASE}/appeals"),
        Some(&body.to_string()),
    )
    .await
}

pub async fn list_my_appeals_page(
    page_token: Option<&str>,
) -> Result<ListResponse<AppealItem>, ApiError> {
    fetch_page(
        "GET",
        &format!("{API_BASE}/appeals/mine?{}", page_query(page_token)),
        None,
    )
    .await
}

pub async fn list_moderation_appeals_page(
    status: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<AppealItem>, ApiError> {
    let mut url = format!("{API_BASE}/moderation/appeals?{}", page_query(page_token));
    if let Some(status) = status {
        url.push_str(&format!("&status={}", url_encode(status)));
    }
    fetch_page("GET", &url, None).await
}

pub async fn decide_appeal(appeal_id: &str, approve: bool, note: &str) -> Result<(), ApiError> {
    let body = serde_json::json!({ "approve": approve, "note": note });
    fetch_empty(
        "POST",
        &format!(
            "{API_BASE}/moderation/appeals/{}/decision",
            url_encode(appeal_id)
        ),
        Some(&body.to_string()),
    )
    .await
}

pub async fn list_moderation_actions_page(
    page_token: Option<&str>,
) -> Result<ListResponse<ModerationActionItem>, ApiError> {
    fetch_page(
        "GET",
        &format!("{API_BASE}/moderation/actions?{}", page_query(page_token)),
        None,
    )
    .await
}

// --- Cursor pages for Wave-1 paginated social lists ---

pub async fn list_post_comments_page(
    post_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<PostCommentItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/posts/{}/comments?{}",
            url_encode(post_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

pub async fn list_live_sessions_page(
    status: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<LiveSessionItem>, ApiError> {
    let mut url = format!("{API_BASE}/live-sessions?{}", page_query(page_token));
    if let Some(status) = status {
        url.push_str(&format!("&status={}", url_encode(status)));
    }
    fetch_page("GET", &url, None).await
}

pub async fn list_live_messages_page(
    session_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<LiveMessageItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/live-sessions/{}/messages?{}",
            url_encode(session_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

pub async fn list_debates_page(
    status: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<DebateItem>, ApiError> {
    let mut url = format!("{API_BASE}/debates?{}", page_query(page_token));
    if let Some(status) = status {
        url.push_str(&format!("&status={}", url_encode(status)));
    }
    fetch_page("GET", &url, None).await
}

pub async fn list_debate_arguments_page(
    debate_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<DebateArgumentItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/debates/{}/arguments?{}",
            url_encode(debate_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

pub async fn list_contributions_page(
    kind: Option<&str>,
    node_kind: Option<&str>,
    node_id: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<ContributionItem>, ApiError> {
    let mut url = format!("{API_BASE}/contributions?{}", page_query(page_token));
    if let Some(kind) = kind {
        url.push_str(&format!("&kind={}", url_encode(kind)));
    }
    if let (Some(kind), Some(id)) = (node_kind, node_id) {
        url.push_str(&format!(
            "&node_kind={}&node_id={}",
            url_encode(kind),
            url_encode(id)
        ));
    }
    fetch_page("GET", &url, None).await
}

pub async fn list_followers_page(
    user_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<FollowTargetItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/users/{}/followers?{}",
            url_encode(user_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

pub async fn list_my_following_page(
    kind: Option<&str>,
    page_token: Option<&str>,
) -> Result<ListResponse<FollowTargetItem>, ApiError> {
    let mut url = format!("{API_BASE}/me/following?{}", page_query(page_token));
    if let Some(kind) = kind {
        url.push_str(&format!("&kind={}", url_encode(kind)));
    }
    fetch_page("GET", &url, None).await
}

pub async fn list_library_members_page(
    library_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<LibraryMemberItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/libraries/{}/members?{}",
            url_encode(library_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

/// Update a post body (author/admin; server enforces).
pub async fn update_post(post_id: &str, body: &str) -> Result<PostDetailItem, ApiError> {
    let payload = serde_json::json!({ "body": body });
    fetch_json(
        "PATCH",
        &format!("{API_BASE}/posts/{}", url_encode(post_id)),
        Some(&payload.to_string()),
    )
    .await
}

pub async fn delete_post(post_id: &str) -> Result<(), ApiError> {
    fetch_empty(
        "DELETE",
        &format!("{API_BASE}/posts/{}", url_encode(post_id)),
        None,
    )
    .await
}

/// Node-filtered live sessions, cursor page (§2.7 related).
pub async fn list_node_live_sessions_page(
    node_kind: &str,
    node_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<LiveSessionItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/live-sessions?node_kind={}&node_id={}&{}",
            url_encode(node_kind),
            url_encode(node_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}

/// Node-filtered debates, cursor page (§2.7 related).
pub async fn list_node_debates_page(
    node_kind: &str,
    node_id: &str,
    page_token: Option<&str>,
) -> Result<ListResponse<DebateItem>, ApiError> {
    fetch_page(
        "GET",
        &format!(
            "{API_BASE}/debates?node_kind={}&node_id={}&{}",
            url_encode(node_kind),
            url_encode(node_id),
            page_query(page_token)
        ),
        None,
    )
    .await
}
