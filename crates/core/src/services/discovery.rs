//! Unified search & new-user discovery (Khetm Stage 3; master
//! plan §9; design contract in `docs/architecture/feed.md`).
//!
//! One query searches files (existing FTS5 index + name substring),
//! folders, libraries, people, and posts. Results respect
//! authorization exactly like feeds: public content is
//! discoverable, Selected only with Read, private never,
//! members-only libraries hidden from non-members. Live sessions
//! debates, and contributions joined the search arms in Stage 4.
//!
//! Ranking is a documented heuristic, not a relevance engine:
//! title/name prefix match (3) > title/name substring (2) >
//! body/content/description match (1), recency as tiebreak.
//! Pagination is an opaque offset cursor because the merged
//! multi-arm result cannot keyset-paginate (the same approach as
//! the inherited file search).
//!
//! Discovery recommendations are equally simple and honest:
//! public libraries by member count, public files by recent
//! social activity, people by follower count. No fake data, no
//! forced onboarding (§9.1).

use std::collections::{HashMap, HashSet};

use base64::Engine;
use serde::Serialize;

use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::permissions;

use super::Actor;
use super::feed::{
    ActorSummary, ContributionSummary, DebateSummary, LibrarySummary, LiveSummary, NodeSummary,
    PostSummary, load_contribution_summaries, load_debate_summaries, load_library_summaries,
    load_live_summaries, load_node_summaries, load_post_summaries, load_user_identities,
};

/// Entity-type filter for unified search (§9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnifiedType {
    All,
    Files,
    Folders,
    Libraries,
    People,
    Posts,
    Debates,
    Live,
    Contributions,
}

impl UnifiedType {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value {
            "all" => Ok(Self::All),
            "files" => Ok(Self::Files),
            "folders" | "repositories" => Ok(Self::Folders),
            "libraries" => Ok(Self::Libraries),
            "people" => Ok(Self::People),
            "posts" => Ok(Self::Posts),
            "debates" => Ok(Self::Debates),
            "live" => Ok(Self::Live),
            "contributions" => Ok(Self::Contributions),
            _ => Err(AppError::validation_failed("search.invalid_type")),
        }
    }

    fn includes(&self, kind: &str) -> bool {
        match self {
            Self::All => true,
            Self::Files => kind == "file",
            Self::Folders => kind == "folder",
            Self::Libraries => kind == "library",
            Self::People => kind == "user",
            Self::Posts => kind == "post",
            Self::Live => kind == "live_session",
            Self::Debates => kind == "debate",
            Self::Contributions => kind == "contribution",
        }
    }
}

/// One unified-search result.
#[derive(Debug, Clone, Serialize)]
pub struct UnifiedHit {
    /// `file` | `folder` | `library` | `user` | `post` |
    /// `live_session` | `debate` | `contribution`.
    pub kind: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// Heuristic rank bucket (3 prefix, 2 substring, 1 body).
    pub score: i64,
    pub created_at: i64,
    pub library: Option<LibrarySummary>,
    pub node: Option<NodeSummary>,
    /// Structured entity summaries (B-07): exactly the field
    /// matching `kind` is populated when the entity is visible.
    pub actor: Option<ActorSummary>,
    pub post: Option<PostSummary>,
    pub live: Option<LiveSummary>,
    pub debate: Option<DebateSummary>,
    pub contribution: Option<ContributionSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnifiedSearchPage {
    pub items: Vec<UnifiedHit>,
    pub next_cursor: Option<String>,
}

pub const SEARCH_PAGE_DEFAULT: i64 = 20;
pub const SEARCH_PAGE_MAX: i64 = 50;
/// Candidates fetched per arm before visibility filtering.
const ARM_FETCH: i64 = 200;

fn encode_offset(offset: i64) -> String {
    let raw = serde_json::json!({ "o": offset });
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw.to_string())
}

fn decode_offset(token: &str) -> AppResult<i64> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(token)
        .map_err(|_| AppError::validation_failed("pagination.invalid_token"))?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::validation_failed("pagination.invalid_token"))?;
    value
        .get("o")
        .and_then(serde_json::Value::as_i64)
        .filter(|offset| *offset >= 0)
        .ok_or_else(|| AppError::validation_failed("pagination.invalid_token"))
}

/// Rank bucket for a title against the query terms.
fn title_score(title: &str, terms: &[String]) -> i64 {
    let lowered = title.to_lowercase();
    if terms.iter().any(|term| lowered.starts_with(term.as_str())) {
        3
    } else if terms.iter().any(|term| lowered.contains(term.as_str())) {
        2
    } else {
        1
    }
}

fn like_pattern(term: &str) -> String {
    // Terms are alphanumeric-only (search_terms), so no LIKE
    // wildcards can survive into the pattern.
    format!("%{term}%")
}

/// Unified search across entity types, authorization-respecting.
pub async fn unified_search(
    db: &Db,
    actor: &Actor,
    raw_query: &str,
    ty: UnifiedType,
    cursor: Option<&str>,
    limit: i64,
) -> AppResult<UnifiedSearchPage> {
    let limit = limit.clamp(1, SEARCH_PAGE_MAX) as usize;
    let offset = match cursor {
        Some(token) => decode_offset(token)? as usize,
        None => 0,
    };
    let terms = super::search::search_terms(raw_query)?;
    let mut hits: Vec<UnifiedHit> = Vec::new();

    if ty.includes("file") {
        hits.extend(search_files_arm(db, actor, raw_query, &terms).await?);
    }
    if ty.includes("folder") {
        hits.extend(search_folders_arm(db, actor, &terms).await?);
    }
    if ty.includes("library") {
        hits.extend(search_libraries_arm(db, actor, &terms).await?);
    }
    if ty.includes("user") {
        hits.extend(search_people_arm(db, actor, &terms).await?);
    }
    if ty.includes("post") {
        hits.extend(search_posts_arm(db, actor, &terms).await?);
    }
    if ty.includes("live_session") {
        hits.extend(search_live_arm(db, actor, &terms).await?);
    }
    if ty.includes("debate") {
        hits.extend(search_debates_arm(db, actor, &terms).await?);
    }
    if ty.includes("contribution") {
        hits.extend(search_contributions_arm(db, actor, &terms).await?);
    }

    hits.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    let total = hits.len();
    let mut items: Vec<UnifiedHit> = hits.into_iter().skip(offset).take(limit).collect();
    enrich_hits(db, actor, &mut items).await?;
    let next_cursor = if offset + items.len() < total {
        Some(encode_offset((offset + items.len()) as i64))
    } else {
        None
    };
    Ok(UnifiedSearchPage { items, next_cursor })
}

/// Attach structured summaries to one page of hits (B-07), batched
/// per kind. Visibility was already decided by the search arms.
async fn enrich_hits(db: &Db, actor: &Actor, items: &mut [UnifiedHit]) -> AppResult<()> {
    let ids_of = |kind: &str| -> Vec<String> {
        items
            .iter()
            .filter(|hit| hit.kind == kind)
            .map(|hit| hit.id.clone())
            .collect()
    };
    let people = load_user_identities(db, &ids_of("user")).await?;
    let posts = load_post_summaries(db, actor, &ids_of("post")).await?;
    let live = load_live_summaries(db, &ids_of("live_session")).await?;
    let debates = load_debate_summaries(db, &ids_of("debate")).await?;
    let contributions = load_contribution_summaries(db, &ids_of("contribution")).await?;
    for hit in items.iter_mut() {
        match hit.kind.as_str() {
            "user" => {
                if let Some((name, avatar)) = people.get(&hit.id) {
                    hit.actor = Some(ActorSummary {
                        id: hit.id.clone(),
                        name: name.clone(),
                        avatar_url: avatar.clone(),
                    });
                }
            }
            "post" => hit.post = posts.get(&hit.id).cloned(),
            "live_session" => hit.live = live.get(&hit.id).cloned(),
            "debate" => hit.debate = debates.get(&hit.id).cloned(),
            "contribution" => hit.contribution = contributions.get(&hit.id).cloned(),
            _ => {}
        }
    }
    Ok(())
}

async fn search_files_arm(
    db: &Db,
    actor: &Actor,
    raw_query: &str,
    terms: &[String],
) -> AppResult<Vec<UnifiedHit>> {
    // Candidate ids: FTS content/name match ∪ name substring.
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let match_expr = super::search::sanitize_match_query(raw_query)?;
    let fts_ids: Vec<String> = sqlx::query_scalar(
        "SELECT f.id FROM files_fts \
         JOIN files f ON f.rowid = files_fts.rowid \
         WHERE files_fts MATCH ? AND f.is_deleted = 0 AND f.is_blocked = 0 \
         ORDER BY bm25(files_fts, 10.0, 1.0) ASC LIMIT ?",
    )
    .bind(&match_expr)
    .bind(ARM_FETCH)
    .fetch_all(db.pool())
    .await?;
    for id in fts_ids {
        if seen.insert(id.clone()) {
            candidate_ids.push(id);
        }
    }
    for term in terms {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM files \
             WHERE is_deleted = 0 AND is_blocked = 0 AND name LIKE ? \
             ORDER BY updated_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for id in ids {
            if seen.insert(id.clone()) {
                candidate_ids.push(id);
            }
        }
    }
    let keys: Vec<(String, String)> = candidate_ids
        .iter()
        .map(|id| ("file".to_string(), id.clone()))
        .collect();
    let readable = permissions::readable_nodes(db, actor, &keys).await?;
    let summaries = load_node_summaries(db, actor, &keys).await?;
    let created: HashMap<String, i64> = load_created_at(db, "files", &candidate_ids).await?;

    let mut hits = Vec::new();
    for id in candidate_ids {
        let key = ("file".to_string(), id.clone());
        if !readable.contains(&key) {
            continue;
        }
        let Some(node) = summaries.get(&key) else {
            continue;
        };
        hits.push(UnifiedHit {
            kind: "file".to_string(),
            title: node.name.clone(),
            subtitle: node.category.clone().unwrap_or_default(),
            score: title_score(&node.name, terms),
            created_at: created.get(&id).copied().unwrap_or(0),
            library: None,
            node: Some(node.clone()),
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id,
        });
    }
    Ok(hits)
}

async fn search_folders_arm(
    db: &Db,
    actor: &Actor,
    terms: &[String],
) -> AppResult<Vec<UnifiedHit>> {
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM folders \
             WHERE is_deleted = 0 AND is_blocked = 0 AND name LIKE ? \
             ORDER BY updated_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for id in ids {
            if seen.insert(id.clone()) {
                candidate_ids.push(id);
            }
        }
    }
    let keys: Vec<(String, String)> = candidate_ids
        .iter()
        .map(|id| ("folder".to_string(), id.clone()))
        .collect();
    let readable = permissions::readable_nodes(db, actor, &keys).await?;
    let summaries = load_node_summaries(db, actor, &keys).await?;
    let created: HashMap<String, i64> = load_created_at(db, "folders", &candidate_ids).await?;

    let mut hits = Vec::new();
    for id in candidate_ids {
        let key = ("folder".to_string(), id.clone());
        if !readable.contains(&key) {
            continue;
        }
        let Some(node) = summaries.get(&key) else {
            continue;
        };
        hits.push(UnifiedHit {
            kind: "folder".to_string(),
            title: node.name.clone(),
            subtitle: String::new(),
            score: title_score(&node.name, terms),
            created_at: created.get(&id).copied().unwrap_or(0),
            library: None,
            node: Some(node.clone()),
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id,
        });
    }
    Ok(hits)
}

async fn load_created_at(db: &Db, table: &str, ids: &[String]) -> AppResult<HashMap<String, i64>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    // Literal SQL per table (codebase convention).
    let mut query = match table {
        "files" => sqlx::QueryBuilder::new("SELECT id, created_at FROM files WHERE id IN ("),
        _ => sqlx::QueryBuilder::new("SELECT id, created_at FROM folders WHERE id IN ("),
    };
    let mut separated = query.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    separated.push_unseparated(")");
    let rows: Vec<(String, i64)> = query.build_query_as().fetch_all(db.pool()).await?;
    Ok(rows.into_iter().collect())
}

async fn search_libraries_arm(
    db: &Db,
    actor: &Actor,
    terms: &[String],
) -> AppResult<Vec<UnifiedHit>> {
    let mut rows: Vec<(String, String, String, i64)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let found: Vec<(String, String, String, i64)> = sqlx::query_as(
            "SELECT l.id, l.name, l.description, l.created_at FROM libraries l \
             WHERE (l.name LIKE ? OR l.description LIKE ?) \
               AND (l.is_blocked = 0 OR ? = 1) \
               AND (l.visibility = 'public' OR l.owner_id = ? \
                    OR EXISTS(SELECT 1 FROM library_members m \
                              WHERE m.library_id = l.id AND m.user_id = ?) \
                    OR ? = 1) \
             ORDER BY l.created_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(like_pattern(term))
        .bind(i64::from(actor.is_admin))
        .bind(&actor.user_id)
        .bind(&actor.user_id)
        .bind(i64::from(actor.is_admin))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for row in found {
            if seen.insert(row.0.clone()) {
                rows.push(row);
            }
        }
    }
    let ids: Vec<String> = rows.iter().map(|row| row.0.clone()).collect();
    let summaries = load_library_summaries(db, actor, &ids).await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, description, created_at)| UnifiedHit {
            kind: "library".to_string(),
            score: title_score(&name, terms),
            title: name,
            subtitle: description,
            created_at,
            library: summaries.get(&id).cloned(),
            node: None,
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id,
        })
        .collect())
}

async fn search_people_arm(db: &Db, actor: &Actor, terms: &[String]) -> AppResult<Vec<UnifiedHit>> {
    // User blocking (Stage 4): blocked people do not surface.
    let blocked = super::trust::hidden_user_ids(db, actor).await?;
    let mut rows: Vec<(String, String, String, i64, i64)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let found: Vec<(String, String, String, i64, i64)> = sqlx::query_as(
            "SELECT u.id, u.display_name, u.bio, u.created_at, \
             (SELECT COUNT(*) FROM follows f \
              WHERE f.target_kind = 'user' AND f.target_id = u.id) \
             FROM users u \
             WHERE u.display_name LIKE ? OR u.bio LIKE ? \
             ORDER BY u.created_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for row in found {
            if seen.insert(row.0.clone()) {
                rows.push(row);
            }
        }
    }
    Ok(rows
        .into_iter()
        .filter(|(id, _, _, _, _)| !blocked.contains(id))
        .map(|(id, name, bio, created_at, followers)| UnifiedHit {
            kind: "user".to_string(),
            score: title_score(&name, terms),
            title: name,
            subtitle: if bio.is_empty() {
                format!("{followers} followers")
            } else {
                bio
            },
            created_at,
            library: None,
            node: None,
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id,
        })
        .collect())
}

async fn search_posts_arm(db: &Db, actor: &Actor, terms: &[String]) -> AppResult<Vec<UnifiedHit>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        author_id: String,
        author_name: String,
        body: String,
        node_kind: Option<String>,
        node_id: Option<String>,
        created_at: i64,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let found: Vec<Row> = sqlx::query_as(
            "SELECT p.id, p.author_id, u.display_name AS author_name, p.body, \
             p.node_kind, p.node_id, p.created_at \
             FROM posts p JOIN users u ON u.id = p.author_id \
             WHERE p.deleted_at IS NULL AND p.body LIKE ? \
             ORDER BY p.created_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for row in found {
            if seen.insert(row.id.clone()) {
                rows.push(row);
            }
        }
    }
    // Visibility: standalone / author / admin / library visible /
    // node readable (same rules as feeds).
    let node_keys: Vec<(String, String)> = rows
        .iter()
        .filter_map(|row| match (&row.node_kind, &row.node_id) {
            (Some(kind), Some(id)) if kind != "library" => Some((kind.clone(), id.clone())),
            _ => None,
        })
        .collect();
    let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
    let library_ids: Vec<String> = rows
        .iter()
        .filter_map(|row| match (&row.node_kind, &row.node_id) {
            (Some(kind), Some(id)) if kind == "library" => Some(id.clone()),
            _ => None,
        })
        .collect();
    let visible_libraries = super::feed::visible_library_ids(db, actor, &library_ids).await?;

    let mut hits = Vec::new();
    for row in rows {
        let viewable = actor.is_admin
            || row.author_id == actor.user_id
            || match (row.node_kind.as_deref(), row.node_id.as_deref()) {
                (None, _) => true,
                (Some("library"), Some(library_id)) => visible_libraries.contains(library_id),
                (Some(kind), Some(node_id)) => {
                    readable.contains(&(kind.to_string(), node_id.to_string()))
                }
                _ => false,
            };
        if !viewable {
            continue;
        }
        let excerpt: String = row.body.chars().take(160).collect();
        hits.push(UnifiedHit {
            kind: "post".to_string(),
            title: excerpt,
            subtitle: row.author_name,
            score: 1,
            created_at: row.created_at,
            library: None,
            node: None,
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id: row.id,
        });
    }
    Ok(hits)
}

async fn search_live_arm(db: &Db, actor: &Actor, terms: &[String]) -> AppResult<Vec<UnifiedHit>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        host_id: String,
        host_name: String,
        title: String,
        node_kind: String,
        node_id: String,
        status: String,
        created_at: i64,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let found: Vec<Row> = sqlx::query_as(
            "SELECT s.id, s.host_id, u.display_name AS host_name, s.title, \
             s.node_kind, s.node_id, s.status, s.created_at \
             FROM live_sessions s JOIN users u ON u.id = s.host_id \
             WHERE s.deleted_at IS NULL \
               AND s.status IN ('scheduled', 'live') \
               AND (s.title LIKE ? OR s.description LIKE ?) \
             ORDER BY s.created_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for row in found {
            if seen.insert(row.id.clone()) {
                rows.push(row);
            }
        }
    }
    // Visibility follows the associated content (same rule as
    // feeds and the live service).
    let node_keys: Vec<(String, String)> = rows
        .iter()
        .filter(|row| row.node_kind != "library")
        .map(|row| (row.node_kind.clone(), row.node_id.clone()))
        .collect();
    let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
    let library_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.node_kind == "library")
        .map(|row| row.node_id.clone())
        .collect();
    let visible_libraries = super::feed::visible_library_ids(db, actor, &library_ids).await?;

    let mut hits = Vec::new();
    for row in rows {
        let viewable = actor.is_admin
            || row.host_id == actor.user_id
            || match row.node_kind.as_str() {
                "library" => visible_libraries.contains(&row.node_id),
                kind => readable.contains(&(kind.to_string(), row.node_id.clone())),
            };
        if !viewable {
            continue;
        }
        hits.push(UnifiedHit {
            kind: "live_session".to_string(),
            score: title_score(&row.title, terms),
            title: row.title,
            subtitle: format!("{} · {}", row.status, row.host_name),
            created_at: row.created_at,
            library: None,
            node: None,
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id: row.id,
        });
    }
    Ok(hits)
}

async fn search_debates_arm(
    db: &Db,
    actor: &Actor,
    terms: &[String],
) -> AppResult<Vec<UnifiedHit>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        creator_id: String,
        creator_name: String,
        title: String,
        node_kind: String,
        node_id: String,
        status: String,
        created_at: i64,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let found: Vec<Row> = sqlx::query_as(
            "SELECT d.id, d.creator_id, u.display_name AS creator_name, d.title, \
             d.node_kind, d.node_id, d.status, d.created_at \
             FROM debates d JOIN users u ON u.id = d.creator_id \
             WHERE d.deleted_at IS NULL \
               AND (d.title LIKE ? OR d.description LIKE ?) \
             ORDER BY d.created_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for row in found {
            if seen.insert(row.id.clone()) {
                rows.push(row);
            }
        }
    }
    let node_keys: Vec<(String, String)> = rows
        .iter()
        .filter(|row| row.node_kind != "library")
        .map(|row| (row.node_kind.clone(), row.node_id.clone()))
        .collect();
    let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
    let library_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.node_kind == "library")
        .map(|row| row.node_id.clone())
        .collect();
    let visible_libraries = super::feed::visible_library_ids(db, actor, &library_ids).await?;

    let mut hits = Vec::new();
    for row in rows {
        let viewable = actor.is_admin
            || row.creator_id == actor.user_id
            || match row.node_kind.as_str() {
                "library" => visible_libraries.contains(&row.node_id),
                kind => readable.contains(&(kind.to_string(), row.node_id.clone())),
            };
        if !viewable {
            continue;
        }
        hits.push(UnifiedHit {
            kind: "debate".to_string(),
            score: title_score(&row.title, terms),
            title: row.title,
            subtitle: format!("{} · {}", row.status, row.creator_name),
            created_at: row.created_at,
            library: None,
            node: None,
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id: row.id,
        });
    }
    Ok(hits)
}

async fn search_contributions_arm(
    db: &Db,
    actor: &Actor,
    terms: &[String],
) -> AppResult<Vec<UnifiedHit>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        author_id: String,
        author_name: String,
        kind: String,
        title: String,
        node_kind: String,
        node_id: String,
        created_at: i64,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for term in terms {
        let found: Vec<Row> = sqlx::query_as(
            "SELECT c.id, c.author_id, u.display_name AS author_name, c.kind, \
             c.title, c.node_kind, c.node_id, c.created_at \
             FROM contributions c JOIN users u ON u.id = c.author_id \
             WHERE c.deleted_at IS NULL AND c.status = 'published' \
               AND (c.title LIKE ? OR c.body LIKE ? OR c.original_author LIKE ?) \
             ORDER BY c.created_at DESC LIMIT ?",
        )
        .bind(like_pattern(term))
        .bind(like_pattern(term))
        .bind(like_pattern(term))
        .bind(ARM_FETCH)
        .fetch_all(db.pool())
        .await?;
        for row in found {
            if seen.insert(row.id.clone()) {
                rows.push(row);
            }
        }
    }
    let node_keys: Vec<(String, String)> = rows
        .iter()
        .filter(|row| row.node_kind != "library")
        .map(|row| (row.node_kind.clone(), row.node_id.clone()))
        .collect();
    let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
    let library_ids: Vec<String> = rows
        .iter()
        .filter(|row| row.node_kind == "library")
        .map(|row| row.node_id.clone())
        .collect();
    let visible_libraries = super::feed::visible_library_ids(db, actor, &library_ids).await?;

    let mut hits = Vec::new();
    for row in rows {
        let viewable = actor.is_admin
            || row.author_id == actor.user_id
            || match row.node_kind.as_str() {
                "library" => visible_libraries.contains(&row.node_id),
                kind => readable.contains(&(kind.to_string(), row.node_id.clone())),
            };
        if !viewable {
            continue;
        }
        hits.push(UnifiedHit {
            kind: "contribution".to_string(),
            score: title_score(&row.title, terms),
            title: row.title,
            subtitle: format!("{} · {}", row.kind, row.author_name),
            created_at: row.created_at,
            library: None,
            node: None,
            actor: None,
            post: None,
            live: None,
            debate: None,
            contribution: None,
            id: row.id,
        });
    }
    Ok(hits)
}

// ---- Discovery recommendations ----

#[derive(Debug, Clone, Serialize)]
pub struct SuggestedPerson {
    pub id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub bio: String,
    pub follower_count: i64,
    pub is_following: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Discovery {
    pub recommended_libraries: Vec<LibrarySummary>,
    pub trending_files: Vec<NodeSummary>,
    pub suggested_people: Vec<SuggestedPerson>,
    /// Currently-live sessions the caller may see (right rail).
    pub live_now: Vec<LiveSummary>,
    /// Open debates the caller may see, most recently argued
    /// first (right rail).
    pub active_debates: Vec<DebateSummary>,
}

/// New-user discovery (§9.1): honest heuristics, documented in
/// `docs/architecture/feed.md`. Works with zero follows.
pub async fn discovery(db: &Db, actor: &Actor, limit: i64) -> AppResult<Discovery> {
    let limit = limit.clamp(1, 20);

    // Public libraries by member count, then recency.
    let library_ids: Vec<String> = sqlx::query_scalar(
        "SELECT l.id FROM libraries l \
         WHERE l.visibility = 'public' AND l.is_blocked = 0 \
         ORDER BY (SELECT COUNT(*) FROM library_members m \
                   WHERE m.library_id = l.id) DESC, \
                  l.created_at DESC, l.id DESC \
         LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    let summaries = load_library_summaries(db, actor, &library_ids).await?;
    let recommended_libraries: Vec<LibrarySummary> = library_ids
        .iter()
        .filter_map(|id| summaries.get(id).cloned())
        .collect();

    // Public files by social activity in the last 30 days, then
    // recency. Only Public mode: trending must never surface
    // Selected metadata to unauthorized viewers.
    let since = now_epoch_ms() - 30 * 24 * 60 * 60 * 1000;
    let file_ids: Vec<String> = sqlx::query_scalar(
        "SELECT f.id FROM files f \
         WHERE f.sharing_mode = 'public' \
           AND f.is_deleted = 0 AND f.is_blocked = 0 \
         ORDER BY (SELECT COUNT(*) FROM social_activities a \
                   WHERE a.node_kind = 'file' AND a.node_id = f.id \
                     AND a.created_at >= ?) DESC, \
                  f.updated_at DESC, f.id DESC \
         LIMIT ?",
    )
    .bind(since)
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    let keys: Vec<(String, String)> = file_ids
        .iter()
        .map(|id| ("file".to_string(), id.clone()))
        .collect();
    let node_summaries = load_node_summaries(db, actor, &keys).await?;
    let trending_files: Vec<NodeSummary> = keys
        .iter()
        .filter_map(|key| node_summaries.get(key).cloned())
        .collect();

    // People by follower count, excluding the caller and people
    // they already follow.
    let people: Vec<(String, String, String, i64, Option<String>)> = sqlx::query_as(
        "SELECT u.id, u.display_name, u.bio, \
         (SELECT COUNT(*) FROM follows f \
          WHERE f.target_kind = 'user' AND f.target_id = u.id) AS followers, u.avatar_blob_hash \
         FROM users u \
         WHERE u.id <> ? \
           AND NOT EXISTS(SELECT 1 FROM follows f2 \
                          WHERE f2.follower_id = ? \
                            AND f2.target_kind = 'user' \
                            AND f2.target_id = u.id) \
         ORDER BY followers DESC, u.created_at DESC, u.id DESC \
         LIMIT ?",
    )
    .bind(&actor.user_id)
    .bind(&actor.user_id)
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    let suggested_people = people
        .into_iter()
        .map(
            |(id, name, bio, follower_count, avatar_hash)| SuggestedPerson {
                avatar_url: super::avatar_url(&id, avatar_hash.as_deref()),
                id,
                name,
                bio,
                follower_count,
                is_following: false,
            },
        )
        .collect();

    // Live now: newest live sessions, visibility-filtered with a
    // bounded candidate scan (visibility follows content).
    let live_candidates: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM live_sessions \
         WHERE status = 'live' AND deleted_at IS NULL \
         ORDER BY started_at DESC, id DESC LIMIT 100",
    )
    .fetch_all(db.pool())
    .await?;
    let mut live_now: Vec<LiveSummary> = Vec::new();
    if !live_candidates.is_empty() {
        let summaries = load_live_summaries(db, &live_candidates).await?;
        let node_keys: Vec<(String, String)> = summaries
            .values()
            .filter(|s| s.node_kind != "library")
            .map(|s| (s.node_kind.clone(), s.node_id.clone()))
            .collect();
        let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
        let library_ids: Vec<String> = summaries
            .values()
            .filter(|s| s.node_kind == "library")
            .map(|s| s.node_id.clone())
            .collect();
        let visible_libraries = super::feed::visible_library_ids(db, actor, &library_ids).await?;
        for id in &live_candidates {
            if live_now.len() >= limit as usize {
                break;
            }
            let Some(summary) = summaries.get(id) else {
                continue;
            };
            let viewable = actor.is_admin
                || summary.host_id == actor.user_id
                || match summary.node_kind.as_str() {
                    "library" => visible_libraries.contains(&summary.node_id),
                    kind => readable.contains(&(kind.to_string(), summary.node_id.clone())),
                };
            if viewable {
                live_now.push(summary.clone());
            }
        }
    }

    // Active debates: open, most recent argument first,
    // visibility-filtered with a bounded candidate scan.
    let debate_candidates: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM debates \
         WHERE status = 'open' AND deleted_at IS NULL \
         ORDER BY COALESCE((SELECT MAX(a.created_at) FROM debate_arguments a \
                             WHERE a.debate_id = debates.id \
                               AND a.deleted_at IS NULL), created_at) DESC, \
                  id DESC LIMIT 100",
    )
    .fetch_all(db.pool())
    .await?;
    let mut active_debates: Vec<DebateSummary> = Vec::new();
    if !debate_candidates.is_empty() {
        let summaries = load_debate_summaries(db, &debate_candidates).await?;
        let node_keys: Vec<(String, String)> = summaries
            .values()
            .filter(|d| d.node_kind != "library")
            .map(|d| (d.node_kind.clone(), d.node_id.clone()))
            .collect();
        let readable = permissions::readable_nodes(db, actor, &node_keys).await?;
        let library_ids: Vec<String> = summaries
            .values()
            .filter(|d| d.node_kind == "library")
            .map(|d| d.node_id.clone())
            .collect();
        let visible_libraries = super::feed::visible_library_ids(db, actor, &library_ids).await?;
        for id in &debate_candidates {
            if active_debates.len() >= limit as usize {
                break;
            }
            let Some(summary) = summaries.get(id) else {
                continue;
            };
            let viewable = actor.is_admin
                || summary.creator_id == actor.user_id
                || match summary.node_kind.as_str() {
                    "library" => visible_libraries.contains(&summary.node_id),
                    kind => readable.contains(&(kind.to_string(), summary.node_id.clone())),
                };
            if viewable {
                active_debates.push(summary.clone());
            }
        }
    }

    Ok(Discovery {
        recommended_libraries,
        trending_files,
        suggested_people,
        live_now,
        active_debates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::RequestMeta;
    use crate::services::libraries::{CreateLibraryRequest, create_library};
    use crate::services::posts::{CreatePostRequest, create_post};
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

    async fn seed_user(db: &Db, id: &str, name: &str) {
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, display_name, created_at, updated_at) \
             VALUES (?, ?, 'x', ?, 0, 0)",
        )
        .bind(id)
        .bind(format!("{id}@example.invalid"))
        .bind(name)
        .execute(db.pool())
        .await
        .expect("seed user");
    }

    async fn seed_file(db: &Db, owner: &str, file_id: &str, name: &str, mode: &str) {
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
             VALUES (?, ?, ?, ?, 'other', 0, ?, 0, 0)",
        )
        .bind(file_id)
        .bind(&root)
        .bind(owner)
        .bind(name)
        .bind(mode)
        .execute(db.pool())
        .await
        .expect("seed file");
    }

    #[tokio::test]
    async fn unified_search_respects_authorization() {
        let db = test_db().await;
        seed_user(&db, "owner-1", "History Owner").await;
        seed_user(&db, "outsider-1", "Outsider").await;
        seed_file(&db, "owner-1", "file-public", "history-notes.txt", "public").await;
        seed_file(
            &db,
            "owner-1",
            "file-private",
            "history-secret.txt",
            "private",
        )
        .await;
        seed_file(
            &db,
            "owner-1",
            "file-selected",
            "history-selected.txt",
            "selected",
        )
        .await;
        let owner = Actor::new("owner-1", false);
        let outsider = Actor::new("outsider-1", false);
        let meta = RequestMeta::default();

        create_library(
            &db,
            &owner,
            &meta,
            &CreateLibraryRequest {
                name: "History Library".to_string(),
                description: String::new(),
                visibility: None,
                membership_policy: None,
            },
        )
        .await
        .expect("public library");
        create_library(
            &db,
            &owner,
            &meta,
            &CreateLibraryRequest {
                name: "History Secret".to_string(),
                description: String::new(),
                visibility: Some("members".to_string()),
                membership_policy: None,
            },
        )
        .await
        .expect("members library");
        create_post(
            &db,
            &owner,
            &meta,
            &CreatePostRequest {
                body: "history discussion".to_string(),
                node_kind: None,
                node_id: None,
                attachment_file_ids: Vec::new(),
            },
        )
        .await
        .expect("post");

        let page = unified_search(&db, &outsider, "history", UnifiedType::All, None, 50)
            .await
            .expect("search");
        let titles: Vec<&str> = page.items.iter().map(|hit| hit.title.as_str()).collect();
        assert!(
            titles.contains(&"history-notes.txt"),
            "public file: {titles:?}"
        );
        assert!(
            titles.contains(&"History Library"),
            "public library: {titles:?}"
        );
        assert!(titles.contains(&"History Owner"), "person: {titles:?}");
        assert!(
            !titles.iter().any(|t| t.contains("secret")),
            "no private/members-only leakage: {titles:?}"
        );
        assert!(
            !titles.contains(&"history-selected.txt"),
            "selected hidden from outsider: {titles:?}"
        );

        // Type filter narrows to one arm.
        let page = unified_search(&db, &outsider, "history", UnifiedType::Libraries, None, 50)
            .await
            .expect("search libraries");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].kind, "library");

        // Debate on public content is found, with the structured
        // summary attached (B-07).
        crate::services::debates::create_debate(
            &db,
            &owner,
            &meta,
            &crate::services::debates::CreateDebateRequest {
                title: "history-debate".to_string(),
                description: String::new(),
                node_kind: "file".to_string(),
                node_id: "file-public".to_string(),
                sides: Vec::new(),
            },
        )
        .await
        .expect("debate");
        let page = unified_search(&db, &outsider, "history", UnifiedType::Debates, None, 50)
            .await
            .expect("search debates");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].title, "history-debate");
        assert!(page.items[0].debate.is_some());
    }

    #[tokio::test]
    async fn discovery_works_with_zero_follows() {
        let db = test_db().await;
        seed_user(&db, "owner-1", "Owner").await;
        seed_user(&db, "new-1", "New User").await;
        seed_file(&db, "owner-1", "file-public", "public.txt", "public").await;
        seed_file(&db, "owner-1", "file-private", "private.txt", "private").await;
        let owner = Actor::new("owner-1", false);
        let newcomer = Actor::new("new-1", false);
        create_library(
            &db,
            &owner,
            &RequestMeta::default(),
            &CreateLibraryRequest {
                name: "Open Library".to_string(),
                description: String::new(),
                visibility: None,
                membership_policy: None,
            },
        )
        .await
        .expect("library");

        let found = discovery(&db, &newcomer, 5).await.expect("discovery");
        assert_eq!(found.recommended_libraries.len(), 1);
        assert_eq!(found.trending_files.len(), 1);
        assert_eq!(found.trending_files[0].id, "file-public");
        assert_eq!(found.suggested_people.len(), 1);
        assert_eq!(found.suggested_people[0].id, "owner-1");
    }
}
