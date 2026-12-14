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

use serde::Serialize;
use sqlx::{Sqlite, Transaction};

use crate::db::now_epoch_ms;
use crate::error::{AppError, AppResult};
use crate::types::Id;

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

        let types = activity_types(&db).await;
        assert_eq!(
            types,
            vec![
                "library_created",
                "library_joined",
                "library_content_added",
                "post_created",
                "follow_created",
                "file_shared",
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
}
