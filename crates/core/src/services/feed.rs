//! Unified social activity & feeds (Khetm Stage 3; master plan §8;
//! design contract in `docs/architecture/feed.md`).
//!
//! One `social_activities` row per social action, written in the
//! same transaction as the mutation it describes. Walls — personal,
//! library, global Discover, global Following — are query-time
//! presentations over that single table; an activity is never
//! duplicated because it appears in several walls (§8.7), and feed
//! generation is query-based with cursor pagination, never a
//! materialized per-user feed (§8.6).
//!
//! This is deliberately separate from the audit log
//! (`activity_events`, written only by [`crate::audit`]): audit
//! events never become social activities, and social activities
//! carry no audit payload. `details` holds small display facts only
//! — never file names or content — so a stale row cannot leak
//! metadata after access is revoked.
//!
//! Visibility is never stored as a verdict. Every feed read
//! re-evaluates the target's *current* visibility (permission
//! engine for nodes, library visibility for libraries, post rules
//! for posts), so making content private, revoking a grant, or
//! leaving a library hides past activities from newly-unauthorized
//! viewers on the next read — including counts, which are computed
//! only over rows the caller may see.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use serde::Serialize;
use sqlx::{Sqlite, Transaction};

use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions::{self, SharingMode};
use crate::types::Id;

use super::Actor;

/// A social activity type. The stored string is the contract
/// (`social_activities.activity_type`). Live/debate/contribution
/// types exist now so the feed category contract is stable; Stage 4
/// adds their producers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityType {
    PostCreated,
    LibraryCreated,
    LibraryJoined,
    LibraryContentAdded,
    FileShared,
    FollowCreated,
    LiveStarted,
    DebateStarted,
    ContributionCreated,
}

impl ActivityType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PostCreated => "post_created",
            Self::LibraryCreated => "library_created",
            Self::LibraryJoined => "library_joined",
            Self::LibraryContentAdded => "library_content_added",
            Self::FileShared => "file_shared",
            Self::FollowCreated => "follow_created",
            Self::LiveStarted => "live_started",
            Self::DebateStarted => "debate_started",
            Self::ContributionCreated => "contribution_created",
        }
    }

    pub fn from_db_value(value: &str) -> AppResult<Self> {
        match value {
            "post_created" => Ok(Self::PostCreated),
            "library_created" => Ok(Self::LibraryCreated),
            "library_joined" => Ok(Self::LibraryJoined),
            "library_content_added" => Ok(Self::LibraryContentAdded),
            "file_shared" => Ok(Self::FileShared),
            "follow_created" => Ok(Self::FollowCreated),
            "live_started" => Ok(Self::LiveStarted),
            "debate_started" => Ok(Self::DebateStarted),
            "contribution_created" => Ok(Self::ContributionCreated),
            _ => Err(AppError::validation_failed("feed.invalid_activity_type")),
        }
    }

    /// The feed category tab this activity belongs to (§8.4).
    pub fn category(&self) -> FeedCategory {
        match self {
            Self::PostCreated => FeedCategory::Posts,
            Self::FileShared | Self::LibraryContentAdded => FeedCategory::Files,
            Self::LibraryCreated | Self::LibraryJoined => FeedCategory::Libraries,
            Self::LiveStarted => FeedCategory::Live,
            Self::DebateStarted => FeedCategory::Debates,
            Self::ContributionCreated => FeedCategory::Contributions,
            // Follows have no dedicated tab; they surface under All
            // on personal/following walls (never Discover).
            Self::FollowCreated => FeedCategory::All,
        }
    }
}

/// A feed category tab (master plan §8.4). Tabs filter the one
/// activity stream; they are not independent publishing systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedCategory {
    All,
    Posts,
    Files,
    Live,
    Debates,
    Libraries,
    Contributions,
}

impl FeedCategory {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "all" => Ok(Self::All),
            "posts" => Ok(Self::Posts),
            "files" => Ok(Self::Files),
            "live" => Ok(Self::Live),
            "debates" => Ok(Self::Debates),
            "libraries" => Ok(Self::Libraries),
            "contributions" => Ok(Self::Contributions),
            _ => Err(AppError::validation_failed("feed.invalid_category")),
        }
    }

    /// Activity types in this tab. `All` is every type (the Discover
    /// wall additionally excludes follows — see the feed queries).
    pub fn activity_types(&self) -> &'static [&'static str] {
        match self {
            Self::All => &[
                "post_created",
                "library_created",
                "library_joined",
                "library_content_added",
                "file_shared",
                "follow_created",
                "live_started",
                "debate_started",
                "contribution_created",
            ],
            Self::Posts => &["post_created"],
            Self::Files => &["file_shared", "library_content_added"],
            Self::Live => &["live_started"],
            Self::Debates => &["debate_started"],
            Self::Libraries => &["library_created", "library_joined"],
            Self::Contributions => &["contribution_created"],
        }
    }
}

/// One activity to record, built by the mutating service and written
/// inside its transaction via [`record`].
#[derive(Debug, Clone)]
pub struct NewActivity {
    pub actor_id: String,
    pub activity_type: ActivityType,
    /// `post` | `library` | `file` | `folder` | `user` | …
    pub target_kind: Option<String>,
    pub target_id: Option<String>,
    /// Library context, when the action happened in/around one.
    pub library_id: Option<String>,
    /// Related file/folder (`file` | `folder`), when any.
    pub node_kind: Option<String>,
    pub node_id: Option<String>,
    /// Small display facts only — never names or content.
    pub details: serde_json::Value,
}

impl NewActivity {
    pub fn new(actor_id: &str, activity_type: ActivityType) -> Self {
        Self {
            actor_id: actor_id.to_string(),
            activity_type,
            target_kind: None,
            target_id: None,
            library_id: None,
            node_kind: None,
            node_id: None,
            details: serde_json::json!({}),
        }
    }

    pub fn target(mut self, kind: &str, id: &str) -> Self {
        self.target_kind = Some(kind.to_string());
        self.target_id = Some(id.to_string());
        self
    }

    pub fn library(mut self, library_id: &str) -> Self {
        self.library_id = Some(library_id.to_string());
        self
    }

    pub fn node(mut self, kind: &str, id: &str) -> Self {
        self.node_kind = Some(kind.to_string());
        self.node_id = Some(id.to_string());
        self
    }

    pub fn details(mut self, details: serde_json::Value) -> Self {
        self.details = details;
        self
    }
}

/// Record one social activity inside the caller's transaction, so
/// the activity and the mutation commit or roll back together.
/// Returns the new activity id.
pub async fn record(tx: &mut Transaction<'_, Sqlite>, activity: &NewActivity) -> AppResult<String> {
    let id = Id::new().to_string();
    sqlx::query(
        "INSERT INTO social_activities \
         (id, actor_id, activity_type, target_kind, target_id, \
          library_id, node_kind, node_id, details, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&activity.actor_id)
    .bind(activity.activity_type.as_str())
    .bind(&activity.target_kind)
    .bind(&activity.target_id)
    .bind(&activity.library_id)
    .bind(&activity.node_kind)
    .bind(&activity.node_id)
    .bind(serde_json::to_string(&activity.details)?)
    .bind(now_epoch_ms())
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

// ---- Feed queries (walls) ----

/// Which wall to present (master plan §8.1–8.3). Walls are
/// presentations over the one activity table, never destinations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wall {
    /// Global Discover: public-facing stream, no follows.
    Discover,
    /// Global Following: followed users / libraries / files.
    Following,
    /// A user's wall: their activities + follows targeting them.
    Personal(String),
    /// A library's wall: activities in its context.
    Library(String),
}

/// Default / maximum feed page size.
pub const FEED_PAGE_DEFAULT: i64 = 20;
pub const FEED_PAGE_MAX: i64 = 50;
/// Candidate rows scanned per visibility batch, and the most a
/// single page request will scan before returning a cursor.
const FEED_SCAN_BATCH: i64 = 200;
const FEED_SCAN_MAX: usize = 2000;

#[derive(Debug, Clone, Serialize)]
pub struct ActorSummary {
    pub id: String,
    pub name: String,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LibrarySummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub cover_url: Option<String>,
    pub owner_id: String,
    pub owner_name: String,
    pub owner_avatar_url: Option<String>,
    pub visibility: String,
    pub member_count: i64,
    pub follower_count: i64,
    pub is_member: bool,
    pub is_following: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeSummary {
    /// `file` | `folder`.
    pub kind: String,
    pub id: String,
    pub name: String,
    pub sharing_mode: SharingMode,
    /// File category; `None` for folders.
    pub category: Option<String>,
    /// Current-version size for files; `None` for folders.
    pub size_bytes: Option<i64>,
    pub owner_id: String,
    pub owner_name: String,
    pub owner_avatar_url: Option<String>,
    pub mime_type: Option<String>,
    pub thumbnail_url: Option<String>,
    pub thumbnail_status: Option<String>,
    pub page_count: Option<i64>,
    /// Follow state/count (files only; folders are not followable).
    pub is_following: bool,
    pub follower_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PostSummary {
    pub id: String,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub body: String,
    pub node_kind: Option<String>,
    pub node_id: Option<String>,
    pub attachments: Vec<super::posts::AttachmentView>,
    pub comment_count: i64,
    pub reaction_count: i64,
    pub my_reaction: Option<String>,
    pub created_at: i64,
}

/// Live session card summary (Stage 4). Present only when the
/// caller may see the session (visibility follows its content).
#[derive(Debug, Clone, Serialize)]
pub struct LiveSummary {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `scheduled` | `live` | `ended` | `cancelled`.
    pub status: String,
    pub host_id: String,
    pub host_name: String,
    pub host_avatar_url: Option<String>,
    pub node_kind: String,
    pub node_id: String,
    pub viewer_count: i64,
    pub scheduled_at: Option<i64>,
    pub started_at: Option<i64>,
    /// External transport join URL, when the host set one
    /// (decision #9 seam). Only ever hydrated for viewers who may
    /// see the session.
    pub join_url: Option<String>,
}

/// Debate card summary (Stage 4). Present only when the caller
/// may see the debate (visibility follows its content).
#[derive(Debug, Clone, Serialize)]
pub struct DebateSummary {
    pub id: String,
    pub title: String,
    pub description: String,
    /// `open` | `closed`.
    pub status: String,
    pub creator_id: String,
    pub creator_name: String,
    pub creator_avatar_url: Option<String>,
    pub node_kind: String,
    pub node_id: String,
    pub participant_count: i64,
    pub argument_count: i64,
    pub created_at: i64,
}

/// Contribution card summary (Stage 4). Present only when the
/// caller may see the contribution (visibility follows content).
#[derive(Debug, Clone, Serialize)]
pub struct ContributionSummary {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub author_id: String,
    pub author_name: String,
    pub author_avatar_url: Option<String>,
    pub node_kind: String,
    pub node_id: String,
    pub original_author: String,
    pub created_at: i64,
}

/// One feed card: the activity plus hydrated, visibility-checked
/// summaries. Summaries are only present when the caller may see
/// the underlying entity.
#[derive(Debug, Clone, Serialize)]
pub struct FeedItem {
    pub id: String,
    #[serde(rename = "type")]
    pub activity_type: ActivityType,
    pub category: FeedCategory,
    pub actor: ActorSummary,
    pub library: Option<LibrarySummary>,
    pub post: Option<PostSummary>,
    pub live: Option<LiveSummary>,
    pub debate: Option<DebateSummary>,
    pub contribution: Option<ContributionSummary>,
    pub node: Option<NodeSummary>,
    pub target_user: Option<ActorSummary>,
    pub details: serde_json::Value,
    pub created_at: i64,
}

/// One page of a wall. `next_cursor` is opaque; pass it back for
/// the next page. `None` means the wall is exhausted.
#[derive(Debug, Clone, Serialize)]
pub struct FeedPage {
    pub items: Vec<FeedItem>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct ActivityRow {
    id: String,
    actor_id: String,
    activity_type: String,
    target_kind: Option<String>,
    target_id: Option<String>,
    library_id: Option<String>,
    node_kind: Option<String>,
    node_id: Option<String>,
    details: String,
    created_at: i64,
}

/// Opaque keyset cursor: the last scanned `(created_at, id)`.
fn encode_cursor(created_at: i64, id: &str) -> String {
    let raw = serde_json::json!({ "c": created_at, "id": id });
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.to_string())
}

fn decode_cursor(token: &str) -> AppResult<(i64, String)> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(token)
        .map_err(|_| AppError::validation_failed("pagination.invalid_token"))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::validation_failed("pagination.invalid_token"))?;
    let created_at = value
        .get("c")
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| AppError::validation_failed("pagination.invalid_token"))?;
    let id = value
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| AppError::validation_failed("pagination.invalid_token"))?
        .to_string();
    Ok((created_at, id))
}

/// Fetch one page of a wall, newest first, visibility-filtered.
///
/// Candidates are scanned in batches; each batch's visibility is
/// evaluated with batched lookups (permission engine for nodes,
/// library visibility, post rules), so a page costs a bounded
/// number of queries regardless of how many candidates are hidden.
/// The cursor advances past scanned rows, so filtering never
/// repeats or skips visible rows and concurrent inserts do not
/// disturb pagination.
pub async fn wall_feed(
    db: &Db,
    actor: &Actor,
    wall: &Wall,
    category: FeedCategory,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<FeedPage> {
    let limit = limit.clamp(1, FEED_PAGE_MAX) as usize;
    if let Wall::Library(library_id) = wall {
        // Invisible library -> NotFound (no existence oracle).
        super::libraries::get_library(db, actor, library_id).await?;
    }
    if let Wall::Personal(user_id) = wall {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users WHERE id = ?)")
            .bind(user_id)
            .fetch_one(db.pool())
            .await?;
        if !exists {
            return Err(AppError::NotFound);
        }
    }

    let mut scan_cursor: Option<(i64, String)> = match cursor {
        Some(token) => Some(decode_cursor(token)?),
        None => None,
    };
    let mut visible: Vec<ActivityRow> = Vec::new();
    let mut scanned = 0usize;
    let mut exhausted = false;

    while visible.len() < limit && scanned < FEED_SCAN_MAX {
        let batch = fetch_candidates(db, actor, wall, category, scan_cursor.as_ref()).await?;
        if batch.is_empty() {
            exhausted = true;
            break;
        }
        let batch_len = batch.len();
        if let Some(last) = batch.last() {
            scan_cursor = Some((last.created_at, last.id.clone()));
        }
        scanned += batch_len;
        let kept = filter_visible(db, actor, batch).await?;
        visible.extend(kept);
        if batch_len < FEED_SCAN_BATCH as usize {
            exhausted = true;
            break;
        }
    }

    // If we collected more than a page (batch overshoot), the
    // cursor must resume after the last *returned* row — but rows
    // between it and the scan cursor were already evaluated and
    // some were visible. Returning them next page requires the
    // cursor to point at the last returned row; hidden rows in
    // between are simply re-scanned and re-hidden.
    let has_more = visible.len() > limit || !exhausted;
    visible.truncate(limit);
    let next_cursor = if has_more {
        visible
            .last()
            .map(|row| encode_cursor(row.created_at, &row.id))
            .or_else(|| {
                scan_cursor
                    .as_ref()
                    .map(|(created_at, id)| encode_cursor(*created_at, id))
            })
    } else {
        None
    };
    let items = hydrate(db, actor, visible).await?;
    Ok(FeedPage { items, next_cursor })
}

async fn fetch_candidates(
    db: &Db,
    actor: &Actor,
    wall: &Wall,
    category: FeedCategory,
    cursor: Option<&(i64, String)>,
) -> AppResult<Vec<ActivityRow>> {
    let mut query = sqlx::QueryBuilder::new(
        "SELECT id, actor_id, activity_type, target_kind, target_id, \
         library_id, node_kind, node_id, details, created_at \
         FROM social_activities WHERE activity_type IN (",
    );
    let mut separated = query.separated(", ");
    for ty in category.activity_types() {
        // Discover never surfaces follows (documented decision).
        if *wall == Wall::Discover && *ty == "follow_created" {
            continue;
        }
        separated.push_bind(*ty);
    }
    separated.push_unseparated(")");
    match wall {
        Wall::Discover => {}
        Wall::Following => {
            query.push(
                " AND (actor_id IN (SELECT target_id FROM follows \
                   WHERE follower_id = ",
            );
            query.push_bind(&actor.user_id);
            query.push(
                " AND target_kind = 'user') \
                 OR library_id IN (SELECT target_id FROM follows \
                   WHERE follower_id = ",
            );
            query.push_bind(&actor.user_id);
            query.push(
                " AND target_kind = 'library') \
                 OR (node_kind = 'file' AND node_id IN \
                   (SELECT target_id FROM follows WHERE follower_id = ",
            );
            query.push_bind(&actor.user_id);
            query.push(" AND target_kind = 'file')))");
        }
        Wall::Personal(user_id) => {
            query.push(" AND (actor_id = ");
            query.push_bind(user_id);
            query.push(
                " OR (activity_type = 'follow_created' \
                   AND target_kind = 'user' AND target_id = ",
            );
            query.push_bind(user_id);
            query.push("))");
        }
        Wall::Library(library_id) => {
            query.push(" AND library_id = ");
            query.push_bind(library_id);
        }
    }
    if let Some((created_at, id)) = cursor {
        query.push(" AND (created_at < ");
        query.push_bind(*created_at);
        query.push(" OR (created_at = ");
        query.push_bind(*created_at);
        query.push(" AND id < ");
        query.push_bind(id);
        query.push("))");
    }
    query.push(" ORDER BY created_at DESC, id DESC LIMIT ");
    query.push_bind(FEED_SCAN_BATCH);
    let rows = query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows)
}

/// Post facts needed for visibility, loaded in bulk.
#[derive(Debug, Clone, sqlx::FromRow)]
struct PostFacts {
    id: String,
    author_id: String,
    node_kind: Option<String>,
    node_id: Option<String>,
    deleted_at: Option<i64>,
}

/// Live session facts needed for visibility, loaded in bulk.
#[derive(Debug, Clone, sqlx::FromRow)]
struct LiveFacts {
    id: String,
    host_id: String,
    node_kind: String,
    node_id: String,
    deleted_at: Option<i64>,
}

/// Debate facts needed for visibility, loaded in bulk.
#[derive(Debug, Clone, sqlx::FromRow)]
struct DebateFacts {
    id: String,
    creator_id: String,
    node_kind: String,
    node_id: String,
    deleted_at: Option<i64>,
}

/// Contribution facts needed for visibility, loaded in bulk.
#[derive(Debug, Clone, sqlx::FromRow)]
struct ContributionFacts {
    id: String,
    author_id: String,
    node_kind: String,
    node_id: String,
    status: String,
    deleted_at: Option<i64>,
}

/// Which libraries in `ids` may the caller see? Public, member,
/// owner, or admin (mirrors `libraries::can_view`).
pub(crate) async fn visible_library_ids(
    db: &Db,
    actor: &Actor,
    ids: &[String],
) -> AppResult<HashSet<String>> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let mut query = sqlx::QueryBuilder::new("SELECT l.id FROM libraries l WHERE l.id IN (");
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(") AND (l.is_blocked = 0 OR ");
    query.push_bind(i64::from(actor.is_admin));
    query.push(" = 1) AND (l.visibility = 'public' OR l.owner_id = ");
    query.push_bind(&actor.user_id);
    query.push(
        " OR EXISTS(SELECT 1 FROM library_members m \
           WHERE m.library_id = l.id AND m.user_id = ",
    );
    query.push_bind(&actor.user_id);
    query.push(") OR ");
    query.push_bind(i64::from(actor.is_admin));
    query.push(" = 1)");
    let rows: Vec<String> = query.build_query_scalar().fetch_all(db.pool()).await?;
    Ok(rows.into_iter().collect())
}

/// Keep only activities whose target the caller may currently see.
/// All checks are batched: one engine evaluation for every node,
/// one library-visibility query, one post-facts query.
async fn filter_visible(
    db: &Db,
    actor: &Actor,
    batch: Vec<ActivityRow>,
) -> AppResult<Vec<ActivityRow>> {
    // Collect anchors.
    let mut node_keys: Vec<(String, String)> = Vec::new();
    let mut library_ids: Vec<String> = Vec::new();
    let mut post_ids: Vec<String> = Vec::new();
    let mut live_ids: Vec<String> = Vec::new();
    let mut debate_ids: Vec<String> = Vec::new();
    let mut contribution_ids: Vec<String> = Vec::new();
    for row in &batch {
        if let (Some(kind), Some(id)) = (&row.node_kind, &row.node_id) {
            node_keys.push((kind.clone(), id.clone()));
        }
        if let Some(library_id) = &row.library_id {
            library_ids.push(library_id.clone());
        }
        if row.target_kind.as_deref() == Some("post")
            && let Some(post_id) = &row.target_id
        {
            post_ids.push(post_id.clone());
        }
        if row.target_kind.as_deref() == Some("library")
            && let Some(library_id) = &row.target_id
        {
            library_ids.push(library_id.clone());
        }
        if row.target_kind.as_deref() == Some("live_session")
            && let Some(session_id) = &row.target_id
        {
            live_ids.push(session_id.clone());
        }
        if row.target_kind.as_deref() == Some("debate")
            && let Some(debate_id) = &row.target_id
        {
            debate_ids.push(debate_id.clone());
        }
        if row.target_kind.as_deref() == Some("contribution")
            && let Some(contribution_id) = &row.target_id
        {
            contribution_ids.push(contribution_id.clone());
        }
    }

    // Post facts first: associated posts add their own anchors.
    let mut posts: HashMap<String, PostFacts> = HashMap::new();
    if !post_ids.is_empty() {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, author_id, node_kind, node_id, deleted_at \
             FROM posts WHERE id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &post_ids {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<PostFacts> = query.build_query_as().fetch_all(db.pool()).await?;
        for post in rows {
            match (post.node_kind.as_deref(), post.node_id.as_deref()) {
                (Some("library"), Some(library_id)) => {
                    library_ids.push(library_id.to_string());
                }
                (Some(kind), Some(node_id)) => {
                    node_keys.push((kind.to_string(), node_id.to_string()));
                }
                _ => {}
            }
            posts.insert(post.id.clone(), post);
        }
    }

    // Live session facts: associated content adds its own anchors.
    let mut live_sessions: HashMap<String, LiveFacts> = HashMap::new();
    if !live_ids.is_empty() {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, host_id, node_kind, node_id, deleted_at \
             FROM live_sessions WHERE id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &live_ids {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<LiveFacts> = query.build_query_as().fetch_all(db.pool()).await?;
        for session in rows {
            match session.node_kind.as_str() {
                "library" => library_ids.push(session.node_id.clone()),
                kind => node_keys.push((kind.to_string(), session.node_id.clone())),
            }
            live_sessions.insert(session.id.clone(), session);
        }
    }

    // Debate facts: associated content adds its own anchors.
    let mut debates: HashMap<String, DebateFacts> = HashMap::new();
    if !debate_ids.is_empty() {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, creator_id, node_kind, node_id, deleted_at \
             FROM debates WHERE id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &debate_ids {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<DebateFacts> = query.build_query_as().fetch_all(db.pool()).await?;
        for debate in rows {
            match debate.node_kind.as_str() {
                "library" => library_ids.push(debate.node_id.clone()),
                kind => node_keys.push((kind.to_string(), debate.node_id.clone())),
            }
            debates.insert(debate.id.clone(), debate);
        }
    }

    // Contribution facts: associated content adds its own anchors.
    let mut contributions: HashMap<String, ContributionFacts> = HashMap::new();
    if !contribution_ids.is_empty() {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, author_id, node_kind, node_id, status, deleted_at \
             FROM contributions WHERE id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &contribution_ids {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<ContributionFacts> = query.build_query_as().fetch_all(db.pool()).await?;
        for contribution in rows {
            match contribution.node_kind.as_str() {
                "library" => library_ids.push(contribution.node_id.clone()),
                kind => node_keys.push((kind.to_string(), contribution.node_id.clone())),
            }
            contributions.insert(contribution.id.clone(), contribution);
        }
    }

    let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
    let visible_libraries = visible_library_ids(db, actor, &library_ids).await?;
    // User blocking (Stage 4) + suspension: activities by blocked
    // or suspended actors never surface. Admins see everything.
    let blocked_actors = if actor.is_admin {
        HashSet::new()
    } else {
        super::trust::hidden_user_ids(db, actor).await?
    };

    let post_viewable = |post: &PostFacts| -> bool {
        if post.deleted_at.is_some() {
            return false;
        }
        if actor.is_admin || post.author_id == actor.user_id {
            return true;
        }
        match (post.node_kind.as_deref(), post.node_id.as_deref()) {
            (None, _) => true,
            (Some("library"), Some(library_id)) => visible_libraries.contains(library_id),
            (Some(kind), Some(node_id)) => {
                readable.contains(&(kind.to_string(), node_id.to_string()))
            }
            _ => false,
        }
    };

    let mut kept = Vec::new();
    for row in batch {
        if blocked_actors.contains(&row.actor_id) {
            continue;
        }
        let activity_type = ActivityType::from_db_value(&row.activity_type)?;
        let node_readable = match (&row.node_kind, &row.node_id) {
            (Some(kind), Some(id)) => readable.contains(&(kind.clone(), id.clone())),
            _ => false,
        };
        let library_visible = row
            .library_id
            .as_ref()
            .is_some_and(|id| visible_libraries.contains(id));
        let visible =
            match activity_type {
                ActivityType::PostCreated => row
                    .target_id
                    .as_ref()
                    .and_then(|id| posts.get(id))
                    .is_some_and(&post_viewable),
                ActivityType::LibraryCreated | ActivityType::LibraryJoined => library_visible,
                ActivityType::LibraryContentAdded => library_visible && node_readable,
                ActivityType::FileShared => node_readable,
                ActivityType::FollowCreated => match row.target_kind.as_deref() {
                    Some("user") => true,
                    Some("library") => library_visible,
                    Some("file") => node_readable,
                    _ => false,
                },
                // Stage 4: session visibility follows its content
                // (host/admin always), evaluated live like posts.
                ActivityType::LiveStarted => row
                    .target_id
                    .as_ref()
                    .and_then(|id| live_sessions.get(id))
                    .is_some_and(|session| {
                        session.deleted_at.is_none()
                            && (actor.is_admin
                                || session.host_id == actor.user_id
                                || match session.node_kind.as_str() {
                                    "library" => visible_libraries.contains(&session.node_id),
                                    kind => readable
                                        .contains(&(kind.to_string(), session.node_id.clone())),
                                })
                    }),
                ActivityType::DebateStarted => row
                    .target_id
                    .as_ref()
                    .and_then(|id| debates.get(id))
                    .is_some_and(|debate| {
                        debate.deleted_at.is_none()
                            && (actor.is_admin
                                || debate.creator_id == actor.user_id
                                || match debate.node_kind.as_str() {
                                    "library" => visible_libraries.contains(&debate.node_id),
                                    kind => readable
                                        .contains(&(kind.to_string(), debate.node_id.clone())),
                                })
                    }),
                // Stage 4: contribution visibility follows its
                // content (author/admin always); removed
                // contributions are admin-only, deleted hidden.
                ActivityType::ContributionCreated => {
                    row.target_id
                        .as_ref()
                        .and_then(|id| contributions.get(id))
                        .is_some_and(|contribution| {
                            contribution.deleted_at.is_none()
                                && (actor.is_admin
                                    || (contribution.status == "published"
                                        && (contribution.author_id == actor.user_id
                                            || match contribution.node_kind.as_str() {
                                                "library" => visible_libraries
                                                    .contains(&contribution.node_id),
                                                kind => readable.contains(&(
                                                    kind.to_string(),
                                                    contribution.node_id.clone(),
                                                )),
                                            })))
                        })
                }
            };
        if visible {
            kept.push(row);
        }
    }
    Ok(kept)
}

/// Hydrate visible activity rows into feed cards with batched
/// lookups (users, libraries, posts + counts, nodes).
async fn hydrate(db: &Db, actor: &Actor, rows: Vec<ActivityRow>) -> AppResult<Vec<FeedItem>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    // Users: actors + follow targets.
    let mut user_ids: Vec<String> = rows.iter().map(|row| row.actor_id.clone()).collect();
    for row in &rows {
        if row.target_kind.as_deref() == Some("user")
            && let Some(id) = &row.target_id
        {
            user_ids.push(id.clone());
        }
    }
    let user_names = load_user_identities(db, &user_ids).await?;

    // Libraries.
    let library_ids: Vec<String> = rows
        .iter()
        .filter_map(|row| row.library_id.clone())
        .collect();
    let libraries = load_library_summaries(db, actor, &library_ids).await?;

    // Posts.
    let post_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.target_kind.as_deref() == Some("post"))
        .filter_map(|row| row.target_id.clone())
        .collect();
    let posts = load_post_summaries(db, actor, &post_ids).await?;

    // Live sessions.
    let live_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.target_kind.as_deref() == Some("live_session"))
        .filter_map(|row| row.target_id.clone())
        .collect();
    let live = load_live_summaries(db, &live_ids).await?;

    // Debates.
    let debate_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.target_kind.as_deref() == Some("debate"))
        .filter_map(|row| row.target_id.clone())
        .collect();
    let debates = load_debate_summaries(db, &debate_ids).await?;

    // Contributions.
    let contribution_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.target_kind.as_deref() == Some("contribution"))
        .filter_map(|row| row.target_id.clone())
        .collect();
    let contributions = load_contribution_summaries(db, &contribution_ids).await?;

    // Nodes.
    let node_keys: Vec<(String, String)> = rows
        .iter()
        .filter_map(|row| match (&row.node_kind, &row.node_id) {
            (Some(kind), Some(id)) => Some((kind.clone(), id.clone())),
            _ => None,
        })
        .collect();
    let nodes = load_node_summaries(db, actor, &node_keys).await?;

    let mut items = Vec::new();
    for row in rows {
        let activity_type = ActivityType::from_db_value(&row.activity_type)?;
        items.push(FeedItem {
            category: activity_type.category(),
            activity_type,
            actor: ActorSummary {
                name: user_names
                    .get(&row.actor_id)
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default(),
                avatar_url: user_names
                    .get(&row.actor_id)
                    .and_then(|(_, avatar)| avatar.clone()),
                id: row.actor_id.clone(),
            },
            library: row
                .library_id
                .as_ref()
                .and_then(|id| libraries.get(id).cloned()),
            post: row
                .target_id
                .as_ref()
                .filter(|_| row.target_kind.as_deref() == Some("post"))
                .and_then(|id| posts.get(id).cloned()),
            live: row
                .target_id
                .as_ref()
                .filter(|_| row.target_kind.as_deref() == Some("live_session"))
                .and_then(|id| live.get(id).cloned()),
            debate: row
                .target_id
                .as_ref()
                .filter(|_| row.target_kind.as_deref() == Some("debate"))
                .and_then(|id| debates.get(id).cloned()),
            contribution: row
                .target_id
                .as_ref()
                .filter(|_| row.target_kind.as_deref() == Some("contribution"))
                .and_then(|id| contributions.get(id).cloned()),
            node: match (&row.node_kind, &row.node_id) {
                (Some(kind), Some(id)) => nodes.get(&(kind.clone(), id.clone())).cloned(),
                _ => None,
            },
            target_user: if row.target_kind.as_deref() == Some("user") {
                row.target_id.as_ref().map(|id| ActorSummary {
                    name: user_names
                        .get(id)
                        .map(|(name, _)| name.clone())
                        .unwrap_or_default(),
                    avatar_url: user_names.get(id).and_then(|(_, avatar)| avatar.clone()),
                    id: id.clone(),
                })
            } else {
                None
            },
            details: serde_json::from_str(&row.details).unwrap_or(serde_json::Value::Null),
            id: row.id,
            created_at: row.created_at,
        });
    }
    Ok(items)
}

pub(crate) async fn load_user_identities(
    db: &Db,
    ids: &[String],
) -> AppResult<HashMap<String, (String, Option<String>)>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut query = sqlx::QueryBuilder::new(
        "SELECT id, display_name, avatar_blob_hash FROM users WHERE id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<(String, String, Option<String>)> =
        query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, hash)| {
            let avatar = super::avatar_url(&id, hash.as_deref());
            (id, (name, avatar))
        })
        .collect())
}

pub(crate) async fn load_library_summaries(
    db: &Db,
    actor: &Actor,
    ids: &[String],
) -> AppResult<HashMap<String, LibrarySummary>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        name: String,
        description: String,
        cover_blob_hash: Option<String>,
        owner_id: String,
        owner_name: String,
        owner_avatar_hash: Option<String>,
        visibility: String,
        member_count: i64,
        follower_count: i64,
        is_member: bool,
        is_following: bool,
    }
    let mut query = sqlx::QueryBuilder::new(
        "SELECT l.id, l.name, l.description, l.cover_blob_hash, l.owner_id, \
         u.display_name AS owner_name, u.avatar_blob_hash AS owner_avatar_hash, \
         l.visibility, \
         (SELECT COUNT(*) FROM library_members m WHERE m.library_id = l.id) AS member_count, \
         (SELECT COUNT(*) FROM follows f WHERE f.target_kind = 'library' \
            AND f.target_id = l.id) AS follower_count, \
         EXISTS(SELECT 1 FROM library_members m \
                WHERE m.library_id = l.id AND m.user_id = ",
    );
    query.push_bind(&actor.user_id);
    query.push(
        ") AS is_member, \
         EXISTS(SELECT 1 FROM follows f \
                WHERE f.follower_id = ",
    );
    query.push_bind(&actor.user_id);
    query.push(
        " AND f.target_kind = 'library' AND f.target_id = l.id) AS is_following \
         FROM libraries l JOIN users u ON u.id = l.owner_id WHERE l.id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.id.clone(),
                LibrarySummary {
                    cover_url: row
                        .cover_blob_hash
                        .as_ref()
                        .map(|_| format!("/api/v1/libraries/{}/cover", row.id)),
                    owner_avatar_url: super::avatar_url(
                        &row.owner_id,
                        row.owner_avatar_hash.as_deref(),
                    ),
                    id: row.id,
                    name: row.name,
                    description: row.description,
                    owner_id: row.owner_id,
                    owner_name: row.owner_name,
                    visibility: row.visibility,
                    member_count: row.member_count,
                    follower_count: row.follower_count,
                    is_member: row.is_member,
                    is_following: row.is_following,
                },
            )
        })
        .collect())
}

pub(crate) async fn load_live_summaries(
    db: &Db,
    ids: &[String],
) -> AppResult<HashMap<String, LiveSummary>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        title: String,
        description: String,
        status: String,
        host_id: String,
        host_name: String,
        host_avatar_hash: Option<String>,
        node_kind: String,
        node_id: String,
        scheduled_at: Option<i64>,
        started_at: Option<i64>,
        join_url: Option<String>,
        viewer_count: i64,
    }
    let mut query = sqlx::QueryBuilder::new(
        "SELECT s.id, s.title, s.description, s.status, s.host_id, \
         u.display_name AS host_name, u.avatar_blob_hash AS host_avatar_hash, s.node_kind, s.node_id, \
         s.scheduled_at, s.started_at, s.join_url, \
         (SELECT COUNT(*) FROM live_participants p \
          WHERE p.session_id = s.id AND p.left_at IS NULL) AS viewer_count \
         FROM live_sessions s JOIN users u ON u.id = s.host_id \
         WHERE s.deleted_at IS NULL AND s.id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.id.clone(),
                LiveSummary {
                    id: row.id,
                    title: row.title,
                    description: row.description,
                    status: row.status,
                    host_avatar_url: super::avatar_url(
                        &row.host_id,
                        row.host_avatar_hash.as_deref(),
                    ),
                    host_id: row.host_id,
                    host_name: row.host_name,
                    node_kind: row.node_kind,
                    node_id: row.node_id,
                    viewer_count: row.viewer_count,
                    scheduled_at: row.scheduled_at,
                    started_at: row.started_at,
                    join_url: row.join_url,
                },
            )
        })
        .collect())
}

pub(crate) async fn load_debate_summaries(
    db: &Db,
    ids: &[String],
) -> AppResult<HashMap<String, DebateSummary>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        title: String,
        description: String,
        status: String,
        creator_id: String,
        creator_name: String,
        creator_avatar_hash: Option<String>,
        node_kind: String,
        node_id: String,
        created_at: i64,
        participant_count: i64,
        argument_count: i64,
    }
    let mut query = sqlx::QueryBuilder::new(
        "SELECT d.id, d.title, d.description, d.status, d.creator_id, \
         u.display_name AS creator_name, u.avatar_blob_hash AS creator_avatar_hash, d.node_kind, d.node_id, d.created_at, \
         (SELECT COUNT(*) FROM debate_participants p \
          WHERE p.debate_id = d.id) AS participant_count, \
         (SELECT COUNT(*) FROM debate_arguments a \
          WHERE a.debate_id = d.id AND a.deleted_at IS NULL) AS argument_count \
         FROM debates d JOIN users u ON u.id = d.creator_id \
         WHERE d.deleted_at IS NULL AND d.id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.id.clone(),
                DebateSummary {
                    id: row.id,
                    title: row.title,
                    description: row.description,
                    status: row.status,
                    creator_avatar_url: super::avatar_url(
                        &row.creator_id,
                        row.creator_avatar_hash.as_deref(),
                    ),
                    creator_id: row.creator_id,
                    creator_name: row.creator_name,
                    node_kind: row.node_kind,
                    node_id: row.node_id,
                    participant_count: row.participant_count,
                    argument_count: row.argument_count,
                    created_at: row.created_at,
                },
            )
        })
        .collect())
}

pub(crate) async fn load_contribution_summaries(
    db: &Db,
    ids: &[String],
) -> AppResult<HashMap<String, ContributionSummary>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        kind: String,
        title: String,
        author_id: String,
        author_name: String,
        author_avatar_hash: Option<String>,
        node_kind: String,
        node_id: String,
        original_author: String,
        created_at: i64,
    }
    let mut query = sqlx::QueryBuilder::new(
        "SELECT c.id, c.kind, c.title, c.author_id, \
         u.display_name AS author_name, u.avatar_blob_hash AS author_avatar_hash, c.node_kind, c.node_id, \
         c.original_author, c.created_at \
         FROM contributions c JOIN users u ON u.id = c.author_id \
         WHERE c.deleted_at IS NULL AND c.status = 'published' AND c.id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.id.clone(),
                ContributionSummary {
                    id: row.id,
                    kind: row.kind,
                    title: row.title,
                    author_avatar_url: super::avatar_url(
                        &row.author_id,
                        row.author_avatar_hash.as_deref(),
                    ),
                    author_id: row.author_id,
                    author_name: row.author_name,
                    node_kind: row.node_kind,
                    node_id: row.node_id,
                    original_author: row.original_author,
                    created_at: row.created_at,
                },
            )
        })
        .collect())
}

pub(crate) async fn load_post_summaries(
    db: &Db,
    actor: &Actor,
    ids: &[String],
) -> AppResult<HashMap<String, PostSummary>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        author_id: String,
        author_name: String,
        author_avatar_hash: Option<String>,
        body: String,
        node_kind: Option<String>,
        node_id: Option<String>,
        created_at: i64,
    }
    let mut query = sqlx::QueryBuilder::new(
        "SELECT p.id, p.author_id, u.display_name AS author_name, u.avatar_blob_hash AS author_avatar_hash, p.body, \
         p.node_kind, p.node_id, p.created_at \
         FROM posts p JOIN users u ON u.id = p.author_id \
         WHERE p.deleted_at IS NULL AND p.id IN (",
    );
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;

    let mut comment_counts: HashMap<String, i64> = HashMap::new();
    let mut reaction_counts: HashMap<String, i64> = HashMap::new();
    let mut my_reactions: HashMap<String, String> = HashMap::new();
    let mut attachments: HashMap<String, Vec<super::posts::AttachmentView>> = HashMap::new();
    if !rows.is_empty() {
        let post_ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();

        let mut query = sqlx::QueryBuilder::new(
            "SELECT post_id, COUNT(*) FROM post_comments \
             WHERE deleted_at IS NULL AND post_id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &post_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(") GROUP BY post_id");
        let counts: Vec<(String, i64)> = query.build_query_as().fetch_all(db.pool()).await?;
        comment_counts.extend(counts);

        let mut query = sqlx::QueryBuilder::new(
            "SELECT target_id, COUNT(*) FROM reactions \
             WHERE target_kind = 'post' AND target_id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &post_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(") GROUP BY target_id");
        let counts: Vec<(String, i64)> = query.build_query_as().fetch_all(db.pool()).await?;
        reaction_counts.extend(counts);

        let mut query = sqlx::QueryBuilder::new(
            "SELECT target_id, kind FROM reactions \
             WHERE target_kind = 'post' AND user_id = ",
        );
        query.push_bind(&actor.user_id);
        query.push(" AND target_id IN (");
        let mut separated = query.separated(", ");
        for id in &post_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(")");
        let mine: Vec<(String, String)> = query.build_query_as().fetch_all(db.pool()).await?;
        my_reactions.extend(mine);

        // Attachments the caller can read (batched engine check),
        // with enriched metadata (B-07).
        let sql = format!(
            "SELECT a.post_id, {} FROM post_attachments a \
             JOIN files f ON f.id = a.file_id \
             LEFT JOIN versions v ON v.id = f.current_version_id \
             WHERE f.is_deleted = 0 AND f.is_blocked = 0 AND a.post_id IN (",
            super::posts::ATTACHMENT_COLUMNS
        );
        let mut query = sqlx::QueryBuilder::new(sql);
        let mut separated = query.separated(", ");
        for id in &post_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(") ORDER BY a.position ASC, a.file_id ASC");
        #[allow(clippy::type_complexity)]
        let rows_att: Vec<(
            String,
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
        )> = query.build_query_as().fetch_all(db.pool()).await?;
        let att_keys: Vec<(String, String)> = rows_att
            .iter()
            .map(|(_, file_id, ..)| ("file".to_string(), file_id.clone()))
            .collect();
        let readable = permissions::readable_nodes(db, actor, &att_keys).await?;
        for (
            post_id,
            file_id,
            name,
            mode,
            owner_id,
            mime,
            category,
            size,
            status,
            artwork,
            pages,
        ) in rows_att
        {
            if readable.contains(&("file".to_string(), file_id.clone())) {
                attachments
                    .entry(post_id)
                    .or_default()
                    .push(super::posts::attachment_view(
                        file_id, name, &mode, owner_id, mime, category, size, status, artwork,
                        pages,
                    )?);
            }
        }
    }

    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.id.clone(),
                PostSummary {
                    comment_count: comment_counts.get(&row.id).copied().unwrap_or(0),
                    reaction_count: reaction_counts.get(&row.id).copied().unwrap_or(0),
                    my_reaction: my_reactions.get(&row.id).cloned(),
                    attachments: attachments.remove(&row.id).unwrap_or_default(),
                    id: row.id,
                    author_avatar_url: super::avatar_url(
                        &row.author_id,
                        row.author_avatar_hash.as_deref(),
                    ),
                    author_id: row.author_id,
                    author_name: row.author_name,
                    body: row.body,
                    node_kind: row.node_kind,
                    node_id: row.node_id,
                    created_at: row.created_at,
                },
            )
        })
        .collect())
}

pub(crate) async fn load_node_summaries(
    db: &Db,
    actor: &Actor,
    keys: &[(String, String)],
) -> AppResult<HashMap<(String, String), NodeSummary>> {
    let mut out = HashMap::new();
    let file_ids: Vec<&str> = keys
        .iter()
        .filter(|(kind, _)| kind == "file")
        .map(|(_, id)| id.as_str())
        .collect();
    let folder_ids: Vec<&str> = keys
        .iter()
        .filter(|(kind, _)| kind == "folder")
        .map(|(_, id)| id.as_str())
        .collect();
    if !file_ids.is_empty() {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: String,
            name: String,
            sharing_mode: String,
            category: String,
            size_bytes: Option<i64>,
            owner_id: String,
            owner_name: String,
            owner_avatar_hash: Option<String>,
            mime_type: Option<String>,
            thumbnail_status: String,
            has_artwork: i64,
            page_count: Option<i64>,
            is_following: bool,
            follower_count: i64,
        }
        let mut query = sqlx::QueryBuilder::new(
            "SELECT f.id, f.name, f.sharing_mode, f.category, v.size_bytes, \
             f.owner_id, u.display_name AS owner_name, \
             u.avatar_blob_hash AS owner_avatar_hash, \
             COALESCE(f.detected_mime, f.extension_mime) AS mime_type, \
             f.thumbnail_status, f.has_artwork, f.page_count, \
             EXISTS(SELECT 1 FROM follows fo WHERE fo.follower_id = ",
        );
        query.push_bind(&actor.user_id);
        query.push(
            " AND fo.target_kind = 'file' AND fo.target_id = f.id) AS is_following, \
             (SELECT COUNT(*) FROM follows fc WHERE fc.target_kind = 'file' \
                AND fc.target_id = f.id) AS follower_count \
             FROM files f LEFT JOIN versions v ON v.id = f.current_version_id \
             JOIN users u ON u.id = f.owner_id WHERE f.id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &file_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(")");
        let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;
        for row in rows {
            let thumbnail_url = if row.category == "image"
                || ((row.category == "audio" || row.category == "video") && row.has_artwork != 0)
            {
                Some(format!(
                    "files/{}/thumbnail?size={}",
                    row.id,
                    crate::config::THUMBNAIL_GRID_PX
                ))
            } else {
                None
            };
            out.insert(
                ("file".to_string(), row.id.clone()),
                NodeSummary {
                    kind: "file".to_string(),
                    owner_avatar_url: super::avatar_url(
                        &row.owner_id,
                        row.owner_avatar_hash.as_deref(),
                    ),
                    id: row.id,
                    name: row.name,
                    sharing_mode: SharingMode::from_db_value(&row.sharing_mode)?,
                    category: Some(row.category),
                    size_bytes: row.size_bytes,
                    owner_id: row.owner_id,
                    owner_name: row.owner_name,
                    mime_type: row.mime_type,
                    thumbnail_url,
                    thumbnail_status: Some(row.thumbnail_status),
                    page_count: row.page_count,
                    is_following: row.is_following,
                    follower_count: row.follower_count,
                },
            );
        }
    }
    if !folder_ids.is_empty() {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: String,
            name: String,
            sharing_mode: String,
            owner_id: String,
            owner_name: String,
            owner_avatar_hash: Option<String>,
        }
        let mut query = sqlx::QueryBuilder::new(
            "SELECT fo.id, fo.name, fo.sharing_mode, fo.owner_id, \
             u.display_name AS owner_name, u.avatar_blob_hash AS owner_avatar_hash \
             FROM folders fo JOIN users u ON u.id = fo.owner_id WHERE fo.id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &folder_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(")");
        let rows: Vec<Row> = query.build_query_as().fetch_all(db.pool()).await?;
        for row in rows {
            out.insert(
                ("folder".to_string(), row.id.clone()),
                NodeSummary {
                    kind: "folder".to_string(),
                    owner_avatar_url: super::avatar_url(
                        &row.owner_id,
                        row.owner_avatar_hash.as_deref(),
                    ),
                    id: row.id,
                    name: row.name,
                    sharing_mode: SharingMode::from_db_value(&row.sharing_mode)?,
                    category: None,
                    size_bytes: None,
                    owner_id: row.owner_id,
                    owner_name: row.owner_name,
                    mime_type: None,
                    thumbnail_url: None,
                    thumbnail_status: None,
                    page_count: None,
                    // Folders are not followable (approved model).
                    is_following: false,
                    follower_count: 0,
                },
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_tabs_cover_every_activity_type() {
        // Every type appears in All, and every non-All tab's types
        // round-trip through the enum.
        let all = FeedCategory::All.activity_types();
        for tab in [
            FeedCategory::Posts,
            FeedCategory::Files,
            FeedCategory::Live,
            FeedCategory::Debates,
            FeedCategory::Libraries,
            FeedCategory::Contributions,
        ] {
            for ty in tab.activity_types() {
                assert!(all.contains(ty), "{ty} missing from All");
                assert_eq!(ActivityType::from_db_value(ty).unwrap().category(), tab);
            }
        }
        assert_eq!(
            ActivityType::FollowCreated.category(),
            FeedCategory::All,
            "follows surface under All only"
        );
    }

    #[test]
    fn category_parse_rejects_unknown() {
        assert!(FeedCategory::parse("bogus").is_err());
        assert_eq!(FeedCategory::parse("files").unwrap(), FeedCategory::Files);
    }
    // ---- DB-backed recording + batched-read equivalence ----

    use crate::db::Db;
    use crate::permissions::{self, Capability};
    use crate::services::libraries::{
        AddContentRequest, CreateLibraryRequest, add_content, create_library, join_library,
    };
    use crate::services::posts::{CreatePostRequest, create_post};
    use crate::services::social::follow;
    use crate::services::{Actor, RequestMeta};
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

    async fn activity_types(db: &Db) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT activity_type FROM social_activities ORDER BY created_at ASC, id ASC",
        )
        .fetch_all(db.pool())
        .await
        .expect("activities")
    }

    #[tokio::test]
    async fn mutations_record_one_activity_each_in_transaction() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "member-1").await;
        seed_file(&db, "owner-1", "file-1", "selected").await;
        let owner = Actor::new("owner-1", false);
        let member = Actor::new("member-1", false);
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
        .expect("create library");
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("join");
        // Idempotent re-join records nothing new.
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("re-join");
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
        create_post(
            &db,
            &owner,
            &meta,
            &CreatePostRequest {
                body: "hello".to_string(),
                node_kind: Some("library".to_string()),
                node_id: Some(library.id.clone()),
                attachment_file_ids: Vec::new(),
            },
        )
        .await
        .expect("create post");
        follow(&db, &member, &meta, "user", "owner-1")
            .await
            .expect("follow");
        // Idempotent re-follow records nothing new.
        follow(&db, &member, &meta, "user", "owner-1")
            .await
            .expect("re-follow");
        permissions::set_sharing_mode(
            &db,
            &owner,
            &meta,
            "file-1",
            permissions::SharingMode::Public,
        )
        .await
        .expect("publish");

        // Same-millisecond timestamps make exact order meaningless;
        // compare as a set.
        let mut types = activity_types(&db).await;
        types.sort();
        assert_eq!(
            types,
            vec![
                "file_shared",
                "follow_created",
                "library_content_added",
                "library_created",
                "library_joined",
                "post_created",
            ]
        );
        // No file names or content in activity details.
        let details: Vec<String> = sqlx::query_scalar("SELECT details FROM social_activities")
            .fetch_all(db.pool())
            .await
            .expect("details");
        assert!(details.iter().all(|d| !d.contains("notes.txt")));
    }

    #[tokio::test]
    async fn readable_nodes_matches_single_can_checks() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "member-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-private", "private").await;
        seed_file(&db, "owner-1", "file-selected", "selected").await;
        seed_file(&db, "owner-1", "file-public", "public").await;
        let owner = Actor::new("owner-1", false);
        let member = Actor::new("member-1", false);
        let outsider = Actor::new("outsider-1", false);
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
        .expect("create library");
        add_content(
            &db,
            &owner,
            &meta,
            &library.id,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-selected".to_string(),
                section_id: None,
            },
        )
        .await
        .expect("add content");
        join_library(&db, &member, &meta, &library.id)
            .await
            .expect("join");

        let nodes: Vec<(String, String)> = ["file-private", "file-selected", "file-public"]
            .iter()
            .map(|id| ("file".to_string(), id.to_string()))
            .collect();
        for actor in [&owner, &member, &outsider] {
            let batch = permissions::readable_nodes(&db, actor, &nodes)
                .await
                .expect("batch");
            for node in &nodes {
                let single = permissions::can(&db, Some(actor), &node.0, &node.1, Capability::Read)
                    .await
                    .expect("single");
                assert_eq!(
                    batch.contains(node),
                    single,
                    "batch/single mismatch for {} as {}",
                    node.1,
                    actor.user_id
                );
            }
        }
    }
    async fn make_library(db: &Db, owner: &Actor, name: &str, visibility: Option<&str>) -> String {
        create_library(
            db,
            owner,
            &RequestMeta::default(),
            &CreateLibraryRequest {
                name: name.to_string(),
                description: String::new(),
                visibility: visibility.map(str::to_string),
                membership_policy: None,
            },
        )
        .await
        .expect("create library")
        .id
    }

    async fn make_post(db: &Db, author: &Actor, body: &str) {
        create_post(
            db,
            author,
            &RequestMeta::default(),
            &CreatePostRequest {
                body: body.to_string(),
                node_kind: None,
                node_id: None,
                attachment_file_ids: Vec::new(),
            },
        )
        .await
        .expect("create post");
    }

    fn item_types(page: &FeedPage) -> Vec<&'static str> {
        page.items
            .iter()
            .map(|item| item.activity_type.as_str())
            .collect()
    }

    #[tokio::test]
    async fn discover_hides_private_selected_and_members_only() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "outsider-1").await;
        seed_file(&db, "owner-1", "file-selected", "selected").await;
        seed_file(&db, "owner-1", "file-public", "public").await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        let public_lib = make_library(&db, &owner, "Public Lib", None).await;
        let _members_lib = make_library(&db, &owner, "Secret Lib", Some("members")).await;
        add_content(
            &db,
            &owner,
            &meta,
            &public_lib,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-selected".to_string(),
                section_id: None,
            },
        )
        .await
        .expect("add selected");
        add_content(
            &db,
            &owner,
            &meta,
            &public_lib,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-public".to_string(),
                section_id: None,
            },
        )
        .await
        .expect("add public");
        make_post(&db, &owner, "standalone hello").await;
        follow(&db, &owner, &meta, "user", "outsider-1")
            .await
            .expect("follow");

        let page = wall_feed(&db, &outsider, &Wall::Discover, FeedCategory::All, None, 50)
            .await
            .expect("discover");
        let mut types = item_types(&page);
        types.sort();
        // Public library + public file + standalone post only.
        // No members-only library, no Selected file, no follows.
        assert_eq!(
            types,
            vec!["library_content_added", "library_created", "post_created"]
        );
        assert!(
            page.items
                .iter()
                .all(|item| item.node.as_ref().map(|n| n.id.as_str()) != Some("file-selected"))
        );

        // The owner sees their Selected reference on the library wall.
        let page = wall_feed(
            &db,
            &owner,
            &Wall::Library(public_lib.clone()),
            FeedCategory::Files,
            None,
            50,
        )
        .await
        .expect("library wall");
        assert_eq!(page.items.len(), 2);

        // Outsider on the same library wall: public file only.
        let page = wall_feed(
            &db,
            &outsider,
            &Wall::Library(public_lib),
            FeedCategory::Files,
            None,
            50,
        )
        .await
        .expect("library wall outsider");
        assert_eq!(page.items.len(), 1);
        assert_eq!(
            page.items[0].node.as_ref().map(|n| n.id.as_str()),
            Some("file-public")
        );

        // Members-only library wall is a 404 for outsiders.
        let secret =
            sqlx::query_scalar::<_, String>("SELECT id FROM libraries WHERE name = 'Secret Lib'")
                .fetch_one(db.pool())
                .await
                .expect("secret id");
        assert!(
            wall_feed(
                &db,
                &outsider,
                &Wall::Library(secret),
                FeedCategory::All,
                None,
                50
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn following_wall_only_followed_sources() {
        let db = test_db().await;
        seed_user(&db, "alice").await;
        seed_user(&db, "bob").await;
        seed_user(&db, "carol").await;
        let alice = Actor::new("alice", false);
        let bob = Actor::new("bob", false);
        let carol = Actor::new("carol", false);
        let meta = RequestMeta::default();

        make_post(&db, &bob, "bob post").await;
        make_post(&db, &carol, "carol post").await;

        // Zero follows: empty following wall, discover still works.
        let page = wall_feed(&db, &alice, &Wall::Following, FeedCategory::All, None, 50)
            .await
            .expect("following empty");
        assert!(page.items.is_empty());
        let page = wall_feed(&db, &alice, &Wall::Discover, FeedCategory::Posts, None, 50)
            .await
            .expect("discover");
        assert_eq!(page.items.len(), 2);

        follow(&db, &alice, &meta, "user", "bob")
            .await
            .expect("follow bob");
        let page = wall_feed(&db, &alice, &Wall::Following, FeedCategory::All, None, 50)
            .await
            .expect("following");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].actor.id, "bob");
        assert_eq!(
            page.items[0].post.as_ref().map(|p| p.body.as_str()),
            Some("bob post")
        );

        // Personal wall of bob, seen by alice: bob's post only
        // (alice's follow of bob also appears: it targets bob).
        let page = wall_feed(
            &db,
            &alice,
            &Wall::Personal("bob".to_string()),
            FeedCategory::All,
            None,
            50,
        )
        .await
        .expect("personal");
        let mut types = item_types(&page);
        types.sort();
        assert_eq!(types, vec!["follow_created", "post_created"]);
    }

    #[tokio::test]
    async fn cursor_pagination_is_stable_and_complete() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "reader-1").await;
        let owner = Actor::new("owner-1", false);
        let reader = Actor::new("reader-1", false);
        for i in 0..7 {
            make_post(&db, &owner, &format!("post {i}")).await;
        }

        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let page = wall_feed(
                &db,
                &reader,
                &Wall::Discover,
                FeedCategory::Posts,
                cursor.as_deref(),
                3,
            )
            .await
            .expect("page");
            seen.extend(page.items.iter().map(|item| item.id.clone()));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(seen.len(), 7);
        let unique: std::collections::HashSet<&String> = seen.iter().collect();
        assert_eq!(unique.len(), 7, "no repeats across pages");

        // Invalid cursor is a validation error, not a panic/500.
        assert!(
            wall_feed(
                &db,
                &reader,
                &Wall::Discover,
                FeedCategory::All,
                Some("not-a-cursor"),
                10,
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn revoking_access_hides_past_activities() {
        let db = test_db().await;
        seed_user(&db, "owner-1").await;
        seed_user(&db, "member-1").await;
        seed_file(&db, "owner-1", "file-1", "selected").await;
        let owner = Actor::new("owner-1", false);
        let member = Actor::new("member-1", false);
        let meta = RequestMeta::default();

        let library_id = make_library(&db, &owner, "History", None).await;
        add_content(
            &db,
            &owner,
            &meta,
            &library_id,
            &AddContentRequest {
                node_kind: "file".to_string(),
                node_id: "file-1".to_string(),
                section_id: None,
            },
        )
        .await
        .expect("add content");
        join_library(&db, &member, &meta, &library_id)
            .await
            .expect("join");

        let page = wall_feed(&db, &member, &Wall::Discover, FeedCategory::Files, None, 50)
            .await
            .expect("discover member");
        assert_eq!(page.items.len(), 1);

        // Leaving the library revokes the derived read; the past
        // activity hides itself on the next read.
        super::super::libraries::leave_library(&db, &member, &meta, &library_id)
            .await
            .expect("leave");
        let page = wall_feed(&db, &member, &Wall::Discover, FeedCategory::Files, None, 50)
            .await
            .expect("discover after leave");
        assert!(page.items.is_empty());
    }
}
