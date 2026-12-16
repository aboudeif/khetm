//! Centralized permission engine (Khetm Stage 1; master plan §5,
//! §11.5; design contract in `docs/architecture/permissions.md`).
//!
//! Every access path — preview/content, download, folder ZIP,
//! thumbnails/media, share links, search visibility, background jobs
//! that expose content — evaluates through [`can`]. No controller or
//! frontend component invents its own authorization logic, and
//! frontend visibility is never an authorization mechanism.
//!
//! Model summary:
//! - Each file/folder has a [`SharingMode`]: Private (owner only),
//!   Selected (specific users, and libraries as dynamic membership
//!   groups), or Public (readable by everyone).
//! - Capabilities ([`Capability`]) are independent: read does not
//!   imply download. All seven are enforced (B-03): an explicit
//!   Allow overrides every Deny; No Rule is not Deny (defaults
//!   decide: authenticated readers may Comment/Broadcast/Debate,
//!   Print follows Download, Share is owner/admin only); an
//!   explicit Deny overrides a default; Blocked (content block,
//!   user block, suspended owner) is highest. Follow never grants
//!   Read — follows are not an input to this engine at all.
//! - Explicit rules ([`PermissionRule`]) allow or deny one capability
//!   for one subject (user / library / public). Absence of a rule is
//!   No Rule, not Deny. Aggregation is Allow-Overrides-Deny: any
//!   applicable allow source wins over every deny.
//! - Blocked content denies everyone except admins.
//!
//! Evaluation order: missing/trashed → blocked → owner/admin →
//! private → any allow source → deny. See [`evaluate`] for the pure
//! decision function (unit-tested without a database) and [`can`] for
//! the database-backed entry point.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::audit::{ActivityEvent, ActorKind, Outcome, record as audit_record};
use crate::db::{Db, now_epoch_ms};
use crate::error::{AppError, AppResult};
use crate::services::grants::{self, GrantRole};
use crate::services::{Actor, RequestMeta, file_snapshot, folder_snapshot};
use crate::types::Id;

/// How a node is shared (master plan §5.1). Stored string is the
/// contract (`files.sharing_mode` / `folders.sharing_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharingMode {
    /// Only the owner (and admins). No external sharing, no library
    /// references.
    Private,
    /// Shared with specific users (and, Stage 2, libraries).
    Selected,
    /// Readable by everyone, including anonymous callers. Download
    /// is not implied (unresolved decision #5).
    Public,
}

impl SharingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Selected => "selected",
            Self::Public => "public",
        }
    }

    pub fn from_db_value(value: &str) -> AppResult<Self> {
        match value {
            "private" => Ok(Self::Private),
            "selected" => Ok(Self::Selected),
            "public" => Ok(Self::Public),
            _ => Err(AppError::validation_failed("sharing.invalid_mode")),
        }
    }

    pub fn all() -> [SharingMode; 3] {
        [Self::Private, Self::Selected, Self::Public]
    }
}

/// An independently grantable capability (master plan §5.4). The
/// catalog is extensible: adding a capability means adding a variant
/// here, a string in the `permission_rules` CHECK, and an explicit
/// default in [`evaluate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Read,
    Download,
    Comment,
    Broadcast,
    Debate,
    Share,
    Print,
}

impl Capability {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Download => "download",
            Self::Comment => "comment",
            Self::Broadcast => "broadcast",
            Self::Debate => "debate",
            Self::Share => "share",
            Self::Print => "print",
        }
    }

    pub fn from_db_value(value: &str) -> AppResult<Self> {
        match value {
            "read" => Ok(Self::Read),
            "download" => Ok(Self::Download),
            "comment" => Ok(Self::Comment),
            "broadcast" => Ok(Self::Broadcast),
            "debate" => Ok(Self::Debate),
            "share" => Ok(Self::Share),
            "print" => Ok(Self::Print),
            _ => Err(AppError::validation_failed("sharing.invalid_capability")),
        }
    }

    pub fn all() -> [Capability; 7] {
        [
            Self::Read,
            Self::Download,
            Self::Comment,
            Self::Broadcast,
            Self::Debate,
            Self::Share,
            Self::Print,
        ]
    }
}

/// Who a permission rule applies to. Library subjects match every
/// current member of that library, evaluated live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubjectKind {
    User,
    Library,
    Public,
}

impl SubjectKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Library => "library",
            Self::Public => "public",
        }
    }

    pub fn from_db_value(value: &str) -> AppResult<Self> {
        match value {
            "user" => Ok(Self::User),
            "library" => Ok(Self::Library),
            "public" => Ok(Self::Public),
            _ => Err(AppError::validation_failed("sharing.invalid_subject")),
        }
    }
}

/// Rule effect. No Rule is the absence of a row, never a stored
/// value, and is not the same as Deny.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    Allow,
    Deny,
}

impl Effect {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }

    pub fn from_db_value(value: &str) -> AppResult<Self> {
        match value {
            "allow" => Ok(Self::Allow),
            "deny" => Ok(Self::Deny),
            _ => Err(AppError::validation_failed("sharing.invalid_effect")),
        }
    }
}

/// One stored permission rule, as returned by the API.
#[derive(Debug, Clone, Serialize)]
pub struct PermissionRule {
    pub id: String,
    /// `"file"` or `"folder"`.
    pub node_kind: String,
    pub node_id: String,
    pub subject_kind: SubjectKind,
    /// User id / library id; empty for the public subject.
    pub subject_id: String,
    pub capability: Capability,
    pub effect: Effect,
    pub created_by: String,
    pub created_at: i64,
}

/// The facts [`evaluate`] decides from. Loaded by [`can`]; built by
/// hand in unit tests.
#[derive(Debug, Clone)]
pub struct AccessFacts {
    pub mode: SharingMode,
    pub is_blocked: bool,
    pub is_deleted: bool,
    /// The caller owns the node. Always false for anonymous callers.
    pub is_owner: bool,
    pub is_admin: bool,
    /// The caller is authenticated (false = anonymous).
    pub is_authenticated: bool,
    /// Recipient-grant role on the node, if any (direct or inherited).
    pub grant_role: Option<GrantRole>,
    /// Explicit rules applicable to this caller: their user rules,
    /// rules for libraries they belong to, and — in Public mode —
    /// public-subject rules. Each entry is (capability, effect);
    /// subject filtering happens at load time.
    pub rules: Vec<(Capability, Effect)>,
    /// The caller is a member of a library that references this node
    /// (or an ancestor folder). Grants Read only, and only outside
    /// Private mode; Download through a library needs an explicit
    /// library-subject allow rule.
    pub library_read: bool,
    /// A user block exists between caller and node owner, in
    /// either direction (Stage 4 trust). Denies every capability
    /// except for admins; the owner is never blocked from their
    /// own node (self-blocks do not exist).
    pub user_blocked: bool,
    /// The node owner's account is suspended (gap closure). Their
    /// content is hidden from everyone except admins; the owner
    /// cannot authenticate while suspended, so this never locks an
    /// active owner out of their own node in practice.
    pub owner_suspended: bool,
}

/// Pure permission decision (master plan §5.3 + §5.5).
///
/// Order: trashed → blocked content (admins excepted) → user
/// block (admins excepted) → owner/admin → private → allow
/// sources → deny. Allow sources: public-mode read,
/// grant-role read/download, and explicit allow rules. Aggregation
/// is Allow-Overrides-Deny, so deny rules never cancel an allow from
/// another source; with no allow source the result is deny (the
/// explicit default for every capability, including the ones whose
/// features land later).
pub fn evaluate(facts: &AccessFacts, capability: Capability) -> bool {
    if facts.is_deleted {
        return false;
    }
    if facts.is_blocked && !facts.is_admin {
        return false;
    }
    // User blocking (Stage 4): a block in either direction denies
    // content access across it, grants and public mode included.
    // Blocked is the highest-priority restriction (§2.8).
    if facts.user_blocked && !facts.is_admin && !facts.is_owner {
        return false;
    }
    if facts.owner_suspended && !facts.is_admin && !facts.is_owner {
        return false;
    }
    if facts.is_owner || facts.is_admin {
        return true;
    }
    // Anonymous is read-only (§2.8): interaction and re-sharing
    // capabilities require an account even under a public Allow.
    if !facts.is_authenticated
        && matches!(
            capability,
            Capability::Comment | Capability::Broadcast | Capability::Debate | Capability::Share
        )
    {
        return false;
    }
    // Recipient grants allow read and download (both roles, FL-21),
    // including inherited folder grants over files whose own mode
    // was never set (default Private). Print follows download for
    // grantees. Comment/Broadcast/Debate follow read for an
    // authenticated grantee (documented reader default, §2.12),
    // unless an explicit Deny rule says otherwise (below).
    let has_allow = |cap: Capability| {
        facts
            .rules
            .iter()
            .any(|(c, e)| *c == cap && *e == Effect::Allow)
    };
    let has_deny = |cap: Capability| {
        facts
            .rules
            .iter()
            .any(|(c, e)| *c == cap && *e == Effect::Deny)
    };
    if facts.grant_role.is_some() {
        match capability {
            Capability::Read | Capability::Download | Capability::Print => return true,
            Capability::Comment | Capability::Broadcast | Capability::Debate
                if facts.is_authenticated && !has_deny(capability) =>
            {
                return true;
            }
            _ => {}
        }
        // An explicit Allow still wins over the grant defaults'
        // silence (e.g. Share granted to a grantee); Private mode
        // does not suppress rules for grantees, who already hold an
        // explicit sharing decision from the owner.
        if has_allow(capability) {
            return true;
        }
        if facts.mode == SharingMode::Private {
            return false;
        }
    } else if facts.mode == SharingMode::Private {
        return false;
    }
    // Allow overrides Deny (§2.8): any applicable explicit Allow
    // wins over every Deny and over defaults.
    if has_allow(capability) {
        return true;
    }
    // Reader defaults. A caller who can read through library
    // membership, Public mode, or an explicit Read allow may also
    // Comment / Broadcast / Debate when authenticated — the
    // documented default that a reader may start a Live/Debate
    // around content they can read (§2.12), extended to comments.
    // Anonymous readers never gain interaction capabilities.
    let is_reader =
        facts.library_read || facts.mode == SharingMode::Public || has_allow(Capability::Read);
    let can_download_default = has_allow(Capability::Download);
    // No Rule is not Deny: with no rule the defaults below decide.
    // An explicit Deny overrides a default (but never an Allow,
    // handled above, and never Public/library Read itself, which
    // is the sharing mode's own decision — owners revoke that by
    // changing mode or membership, not by a rule).
    match capability {
        Capability::Read => is_reader,
        Capability::Download => can_download_default,
        Capability::Comment | Capability::Broadcast | Capability::Debate => {
            facts.is_authenticated && is_reader && !has_deny(capability)
        }
        // Share (re-sharing / granting others) is owner/admin by
        // default; only an explicit Allow (above) extends it.
        Capability::Share => false,
        // Print follows Download: whoever may download may print,
        // unless explicitly denied; an explicit Print Allow above
        // grants printing without download.
        Capability::Print => can_download_default && !has_deny(capability),
    }
}

/// Node row facts needed for evaluation.
struct NodeFacts {
    owner_id: String,
    mode: SharingMode,
    is_blocked: bool,
    is_deleted: bool,
}

async fn load_node_facts(db: &Db, node_kind: &str, node_id: &str) -> AppResult<Option<NodeFacts>> {
    let row: Option<(String, String, i64, i64)> =
        match node_kind {
            "file" => {
                sqlx::query_as(
                    "SELECT owner_id, sharing_mode, is_blocked, is_deleted FROM files WHERE id = ?",
                )
                .bind(node_id)
                .fetch_optional(db.pool())
                .await?
            }
            "folder" => sqlx::query_as(
                "SELECT owner_id, sharing_mode, is_blocked, is_deleted FROM folders WHERE id = ?",
            )
            .bind(node_id)
            .fetch_optional(db.pool())
            .await?,
            _ => return Err(AppError::validation_failed("share.invalid_node_kind")),
        };
    match row {
        Some((owner_id, mode, is_blocked, is_deleted)) => Ok(Some(NodeFacts {
            owner_id,
            mode: SharingMode::from_db_value(&mode)?,
            is_blocked: is_blocked != 0,
            is_deleted: is_deleted != 0,
        })),
        None => Ok(None),
    }
}

/// Whether `actor` (or an anonymous caller when `None`) may exercise
/// `capability` on one node. This is the single authorization entry
/// point for content access; see the module docs for the model.
///
/// A missing node is `Ok(false)`, never an existence oracle: callers
/// map `false` to their existing `NotFound`/`Forbidden` contract.
pub async fn can(
    db: &Db,
    actor: Option<&Actor>,
    node_kind: &str,
    node_id: &str,
    capability: Capability,
) -> AppResult<bool> {
    let Some(node) = load_node_facts(db, node_kind, node_id).await? else {
        return Ok(false);
    };
    // Anonymous actor is exactly the None caller (§2.8).
    let actor = actor.filter(|a| !a.is_anonymous);
    let (is_owner, is_admin, grant_role) = match actor {
        Some(actor) => {
            let grant_role = if actor.is_admin || node.owner_id == actor.user_id {
                None
            } else {
                match node_kind {
                    "file" => grants::grant_role_for_file(db, &actor.user_id, node_id).await?,
                    _ => grants::grant_role_for_folder(db, &actor.user_id, node_id).await?,
                }
            };
            (node.owner_id == actor.user_id, actor.is_admin, grant_role)
        }
        None => (false, false, None),
    };
    // Applicable explicit rules: the caller's user rules, rules for
    // libraries the caller currently belongs to (live membership,
    // plan §5.2), and — in Public mode — public-subject rules.
    let mut rules: Vec<(Capability, Effect)> = Vec::new();
    if node.mode != SharingMode::Private && !is_owner && !is_admin {
        let rows: Vec<(String, String)> = match actor {
            Some(actor) => {
                sqlx::query_as(
                    "SELECT capability, effect FROM permission_rules \
                     WHERE node_kind = ? AND node_id = ? AND ( \
                       (subject_kind = 'user' AND subject_id = ?) \
                       OR (subject_kind = 'library' AND subject_id IN \
                           (SELECT m.library_id FROM library_members m \
                            JOIN libraries l ON l.id = m.library_id \
                            WHERE m.user_id = ? AND l.is_blocked = 0)) \
                       OR (subject_kind = 'public' AND ? = 'public'))",
                )
                .bind(node_kind)
                .bind(node_id)
                .bind(&actor.user_id)
                .bind(&actor.user_id)
                .bind(node.mode.as_str())
                .fetch_all(db.pool())
                .await?
            }
            None => {
                sqlx::query_as(
                    "SELECT capability, effect FROM permission_rules \
                     WHERE node_kind = ? AND node_id = ? \
                       AND subject_kind = 'public' AND ? = 'public'",
                )
                .bind(node_kind)
                .bind(node_id)
                .bind(node.mode.as_str())
                .fetch_all(db.pool())
                .await?
            }
        };
        for (capability, effect) in rows {
            rules.push((
                Capability::from_db_value(&capability)?,
                Effect::from_db_value(&effect)?,
            ));
        }
    }
    let library_read = match actor {
        Some(actor) if !is_owner && !is_admin && node.mode != SharingMode::Private => {
            library_reference_read(db, &actor.user_id, node_kind, node_id).await?
        }
        _ => false,
    };
    let user_blocked = match actor {
        Some(actor) if !is_owner && !is_admin => {
            crate::services::trust::is_blocked_pair(db, &actor.user_id, &node.owner_id).await?
        }
        _ => false,
    };
    let owner_suspended = if is_owner || is_admin {
        false
    } else {
        crate::services::trust::is_suspended(db, &node.owner_id).await?
    };
    Ok(evaluate(
        &AccessFacts {
            mode: node.mode,
            is_blocked: node.is_blocked,
            is_deleted: node.is_deleted,
            is_owner,
            is_admin,
            is_authenticated: actor.is_some(),
            grant_role,
            rules,
            library_read,
            user_blocked,
            owner_suspended,
        },
        capability,
    ))
}

/// Batched Read evaluation for feed/search paths (Stage 3): which
/// of `nodes` (`(kind, id)` pairs) may `actor` read? Semantically
/// identical to calling [`can`] with [`Capability::Read`] per node
/// — same [`evaluate`] decision — but facts are loaded with a
/// bounded number of queries (node rows, ancestor expansion by
/// level, grants, rules, library references) instead of per-node
/// round trips. Missing nodes are simply absent from the result.
pub async fn readable_nodes(
    db: &Db,
    actor: &Actor,
    nodes: &[(String, String)],
) -> AppResult<std::collections::HashSet<(String, String)>> {
    use std::collections::{HashMap, HashSet};

    let mut wanted: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for node in nodes {
        if seen.insert(node.clone()) {
            wanted.push(node.clone());
        }
    }
    if wanted.is_empty() {
        return Ok(HashSet::new());
    }
    let file_ids: Vec<&str> = wanted
        .iter()
        .filter(|(kind, _)| kind == "file")
        .map(|(_, id)| id.as_str())
        .collect();
    let folder_ids: Vec<&str> = wanted
        .iter()
        .filter(|(kind, _)| kind == "folder")
        .map(|(_, id)| id.as_str())
        .collect();

    // Node facts + each file's parent folder (ancestor seed).
    let mut facts: HashMap<(String, String), NodeFacts> = HashMap::new();
    let mut ancestors: HashMap<(String, String), HashSet<String>> = HashMap::new();
    if !file_ids.is_empty() {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, owner_id, sharing_mode, is_blocked, is_deleted, folder_id \
             FROM files WHERE id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &file_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(")");
        let rows: Vec<(String, String, String, i64, i64, String)> =
            query.build_query_as().fetch_all(db.pool()).await?;
        for (id, owner_id, mode, is_blocked, is_deleted, folder_id) in rows {
            ancestors
                .entry(("file".to_string(), id.clone()))
                .or_default()
                .insert(folder_id);
            facts.insert(
                ("file".to_string(), id),
                NodeFacts {
                    owner_id,
                    mode: SharingMode::from_db_value(&mode)?,
                    is_blocked: is_blocked != 0,
                    is_deleted: is_deleted != 0,
                },
            );
        }
    }
    if !folder_ids.is_empty() {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT id, owner_id, sharing_mode, is_blocked, is_deleted \
             FROM folders WHERE id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &folder_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(")");
        let rows: Vec<(String, String, String, i64, i64)> =
            query.build_query_as().fetch_all(db.pool()).await?;
        for (id, owner_id, mode, is_blocked, is_deleted) in rows {
            ancestors
                .entry(("folder".to_string(), id.clone()))
                .or_default()
                .insert(id.clone());
            facts.insert(
                ("folder".to_string(), id),
                NodeFacts {
                    owner_id,
                    mode: SharingMode::from_db_value(&mode)?,
                    is_blocked: is_blocked != 0,
                    is_deleted: is_deleted != 0,
                },
            );
        }
    }

    // Expand ancestor folder sets level by level (grant and library
    // reference inheritance both walk up the folder tree). Bounded
    // by FILE_PATH_MAX_DEPTH like the snapshot walkers.
    let mut parent_of: HashMap<String, Option<String>> = HashMap::new();
    for _ in 0..crate::config::FILE_PATH_MAX_DEPTH {
        let frontier: Vec<String> = ancestors
            .values()
            .flat_map(|set| set.iter())
            .filter(|id| !parent_of.contains_key(*id))
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if frontier.is_empty() {
            break;
        }
        let mut query = sqlx::QueryBuilder::new("SELECT id, parent_id FROM folders WHERE id IN (");
        let mut separated = query.separated(", ");
        for id in &frontier {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<(String, Option<String>)> =
            query.build_query_as().fetch_all(db.pool()).await?;
        for id in &frontier {
            parent_of.entry(id.clone()).or_insert(None);
        }
        for (id, parent_id) in rows {
            parent_of.insert(id, parent_id);
        }
        let mut grew = false;
        for set in ancestors.values_mut() {
            let parents: Vec<String> = set
                .iter()
                .filter_map(|id| parent_of.get(id).cloned().flatten())
                .collect();
            for parent in parents {
                grew |= set.insert(parent);
            }
        }
        if !grew {
            break;
        }
    }

    // Every id that could carry a grant or a library reference for
    // these nodes: the nodes themselves plus ancestor folders.
    let mut grant_targets: HashSet<String> = HashSet::new();
    for node in &wanted {
        grant_targets.insert(node.1.clone());
        if let Some(set) = ancestors.get(node) {
            grant_targets.extend(set.iter().cloned());
        }
    }
    let grant_targets: Vec<String> = grant_targets.into_iter().collect();

    let mut granted: HashSet<(String, String)> = HashSet::new();
    let mut library_refs: HashSet<(String, String)> = HashSet::new();
    if !grant_targets.is_empty() && !actor.is_admin {
        let mut query = sqlx::QueryBuilder::new(
            "SELECT node_kind, node_id FROM grants \
             WHERE grantee_user_id = ",
        );
        query.push_bind(&actor.user_id);
        query.push(" AND node_id IN (");
        let mut separated = query.separated(", ");
        for id in &grant_targets {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<(String, String)> = query.build_query_as().fetch_all(db.pool()).await?;
        granted.extend(rows);

        let mut query = sqlx::QueryBuilder::new(
            "SELECT r.node_kind, r.node_id FROM library_content_references r \
             JOIN library_members m ON m.library_id = r.library_id \
             JOIN libraries l ON l.id = r.library_id AND l.is_blocked = 0 \
             WHERE m.user_id = ",
        );
        query.push_bind(&actor.user_id);
        query.push(" AND r.node_id IN (");
        let mut separated = query.separated(", ");
        for id in &grant_targets {
            separated.push_bind(id);
        }
        separated.push_unseparated(")");
        let rows: Vec<(String, String)> = query.build_query_as().fetch_all(db.pool()).await?;
        library_refs.extend(rows);
    }

    // Explicit rules on the requested nodes, subject-filtered in
    // Rust (user / my libraries / public-in-public-mode).
    let mut rules: HashMap<(String, String), Vec<(Capability, Effect)>> = HashMap::new();
    if !actor.is_admin {
        let my_libraries: HashSet<String> = sqlx::query_scalar(
            "SELECT m.library_id FROM library_members m \
                 JOIN libraries l ON l.id = m.library_id \
                 WHERE m.user_id = ? AND l.is_blocked = 0",
        )
        .bind(&actor.user_id)
        .fetch_all(db.pool())
        .await?
        .into_iter()
        .collect();
        let node_ids: Vec<&str> = wanted.iter().map(|(_, id)| id.as_str()).collect();
        let mut query = sqlx::QueryBuilder::new(
            "SELECT node_kind, node_id, subject_kind, subject_id, capability, effect \
             FROM permission_rules WHERE node_id IN (",
        );
        let mut separated = query.separated(", ");
        for id in &node_ids {
            separated.push_bind(*id);
        }
        separated.push_unseparated(")");
        let rows: Vec<(String, String, String, String, String, String)> =
            query.build_query_as().fetch_all(db.pool()).await?;
        for (node_kind, node_id, subject_kind, subject_id, capability, effect) in rows {
            let key = (node_kind, node_id);
            let Some(node) = facts.get(&key) else {
                continue;
            };
            if node.mode == SharingMode::Private {
                continue;
            }
            let applies = match subject_kind.as_str() {
                "user" => subject_id == actor.user_id,
                "library" => my_libraries.contains(&subject_id),
                "public" => node.mode == SharingMode::Public,
                _ => false,
            };
            if applies {
                rules.entry(key).or_default().push((
                    Capability::from_db_value(&capability)?,
                    Effect::from_db_value(&effect)?,
                ));
            }
        }
    }

    // User blocks between caller and node owners (either
    // direction), batched like every other fact here.
    let blocked_owners: HashSet<String> = if actor.is_admin {
        HashSet::new()
    } else {
        sqlx::query_scalar(
            "SELECT blocked_id FROM user_blocks WHERE blocker_id = ? \
             UNION SELECT blocker_id FROM user_blocks WHERE blocked_id = ?",
        )
        .bind(&actor.user_id)
        .bind(&actor.user_id)
        .fetch_all(db.pool())
        .await?
        .into_iter()
        .collect()
    };

    let suspended_owners: HashSet<String> = if actor.is_admin {
        HashSet::new()
    } else {
        crate::services::trust::suspended_user_ids(db).await?
    };

    let mut readable = HashSet::new();
    for node in &wanted {
        let Some(node_facts) = facts.get(node) else {
            continue;
        };
        let is_owner = !actor.is_anonymous && node_facts.owner_id == actor.user_id;
        let ancestor_set = ancestors.get(node);
        let has_grant = granted.contains(node)
            || ancestor_set.is_some_and(|set| {
                set.iter()
                    .any(|id| granted.contains(&("folder".to_string(), id.clone())))
            });
        let library_read = node_facts.mode != SharingMode::Private
            && (library_refs.contains(node)
                || ancestor_set.is_some_and(|set| {
                    set.iter()
                        .any(|id| library_refs.contains(&("folder".to_string(), id.clone())))
                }));
        let decision = evaluate(
            &AccessFacts {
                mode: node_facts.mode,
                is_blocked: node_facts.is_blocked,
                is_deleted: node_facts.is_deleted,
                is_owner,
                is_admin: actor.is_admin,
                is_authenticated: !actor.is_anonymous,
                grant_role: if has_grant && !is_owner && !actor.is_admin {
                    Some(GrantRole::Viewer)
                } else {
                    None
                },
                rules: rules.get(node).cloned().unwrap_or_default(),
                library_read: library_read && !is_owner && !actor.is_admin,
                user_blocked: blocked_owners.contains(&node_facts.owner_id),
                owner_suspended: suspended_owners.contains(&node_facts.owner_id),
            },
            Capability::Read,
        );
        if decision {
            readable.insert(node.clone());
        }
    }
    Ok(readable)
}

/// Whether `user_id` belongs to a library referencing this node or
/// an ancestor folder of it (plan §5.2). Evaluated live on every
/// check: joining grants, leaving/removal/unreferencing revokes, on
/// the next access. Folder references cover their subtree, mirroring
/// grant inheritance.
async fn library_reference_read(
    db: &Db,
    user_id: &str,
    node_kind: &str,
    node_id: &str,
) -> AppResult<bool> {
    let readable: bool = match node_kind {
        "file" => {
            sqlx::query_scalar(
                "WITH RECURSIVE anc(id) AS ( \
                   SELECT folder_id FROM files WHERE id = ? \
                   UNION ALL \
                   SELECT f.parent_id FROM folders f JOIN anc ON f.id = anc.id \
                   WHERE f.parent_id IS NOT NULL) \
                 SELECT EXISTS( \
                   SELECT 1 FROM library_content_references r \
                   JOIN library_members m ON m.library_id = r.library_id \
                   JOIN libraries l ON l.id = r.library_id AND l.is_blocked = 0 \
                   WHERE m.user_id = ? AND ( \
                     (r.node_kind = 'file' AND r.node_id = ?) \
                     OR (r.node_kind = 'folder' AND r.node_id IN (SELECT id FROM anc))))",
            )
            .bind(node_id)
            .bind(user_id)
            .bind(node_id)
            .fetch_one(db.pool())
            .await?
        }
        "folder" => {
            sqlx::query_scalar(
                "WITH RECURSIVE anc(id) AS ( \
                   SELECT ? \
                   UNION ALL \
                   SELECT f.parent_id FROM folders f JOIN anc ON f.id = anc.id \
                   WHERE f.parent_id IS NOT NULL) \
                 SELECT EXISTS( \
                   SELECT 1 FROM library_content_references r \
                   JOIN library_members m ON m.library_id = r.library_id \
                   JOIN libraries l ON l.id = r.library_id AND l.is_blocked = 0 \
                   WHERE m.user_id = ? \
                     AND r.node_kind = 'folder' \
                     AND r.node_id IN (SELECT id FROM anc))",
            )
            .bind(node_id)
            .bind(user_id)
            .fetch_one(db.pool())
            .await?
        }
        _ => return Err(AppError::validation_failed("share.invalid_node_kind")),
    };
    Ok(readable)
}

/// Whether a share link on this node may serve content: the node
/// exists, is not trashed, is not blocked, and is not Private
/// (Stage 1: setting a node Private, or blocking it, makes its
/// links inert without deleting them).
pub async fn node_link_accessible(db: &Db, node_kind: &str, node_id: &str) -> AppResult<bool> {
    match load_node_facts(db, node_kind, node_id).await? {
        Some(node) => Ok(!node.is_deleted && !node.is_blocked && node.mode != SharingMode::Private),
        None => Ok(false),
    }
}

/// Resolve a node id to (kind, owner), files first — the same
/// resolution order as the grants service. `Ok(None)` when neither a
/// file nor a folder has the id.
async fn resolve_node(db: &Db, node_id: &str) -> AppResult<Option<(&'static str, NodeFacts)>> {
    if let Some(node) = load_node_facts(db, "file", node_id).await? {
        return Ok(Some(("file", node)));
    }
    if let Some(node) = load_node_facts(db, "folder", node_id).await? {
        return Ok(Some(("folder", node)));
    }
    Ok(None)
}

fn require_owner_or_admin(actor: &Actor, node: &NodeFacts) -> AppResult<()> {
    if actor.is_admin || node.owner_id == actor.user_id {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

async fn sharing_event(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    action: &str,
    node_kind: &str,
    node_id: &str,
    details: serde_json::Value,
) -> AppResult<ActivityEvent> {
    let (file_name, file_path) = match node_kind {
        "file" => file_snapshot(db, node_id).await?,
        _ => folder_snapshot(db, node_id).await?,
    };
    Ok(ActivityEvent {
        actor_id: Some(actor.user_id.clone()),
        actor_kind: ActorKind::User,
        actor_label: None,
        actor_ip: meta.actor_ip.clone(),
        user_agent: meta.user_agent.clone(),
        action: action.to_string(),
        target_type: Some(node_kind.to_string()),
        target_id: Some(node_id.to_string()),
        file_id: if node_kind == "file" {
            Some(node_id.to_string())
        } else {
            None
        },
        outcome: Outcome::Success,
        file_name_snapshot: file_name,
        file_path_snapshot: file_path,
        version_id: None,
        details,
        correlation_id: meta.correlation_id.clone(),
    })
}

/// Set a node's sharing mode. Owner or admin only. Setting
/// `private` makes existing grants/links inert (nothing is
/// deleted), but is refused while a library references the node
/// (plan §6: remove it from all libraries first).
pub async fn set_sharing_mode(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    node_id: &str,
    mode: SharingMode,
) -> AppResult<SharingMode> {
    let (node_kind, node) = resolve_node(db, node_id).await?.ok_or(AppError::NotFound)?;
    require_owner_or_admin(actor, &node)?;
    if mode == SharingMode::Private
        && crate::services::libraries::node_is_referenced(db, node_kind, node_id).await?
    {
        return Err(AppError::validation_failed("sharing.referenced_by_library"));
    }
    // Build the audit event before opening the write transaction:
    // its snapshot reads must not run against the pool while the
    // transaction holds the write lock.
    let event = sharing_event(
        db,
        actor,
        meta,
        "share.visibility_changed",
        node_kind,
        node_id,
        json!({ "from": node.mode.as_str(), "to": mode.as_str() }),
    )
    .await?;
    let mut tx = db.pool().begin().await?;
    // Literal SQL per table: no string-concatenated SQL reaches the
    // driver (codebase convention; sqlx 0.9 enforces it).
    match node_kind {
        "file" => {
            sqlx::query("UPDATE files SET sharing_mode = ?, updated_at = ? WHERE id = ?")
                .bind(mode.as_str())
                .bind(now_epoch_ms())
                .bind(node_id)
                .execute(&mut *tx)
                .await?;
        }
        _ => {
            sqlx::query("UPDATE folders SET sharing_mode = ?, updated_at = ? WHERE id = ?")
                .bind(mode.as_str())
                .bind(now_epoch_ms())
                .bind(node_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    audit_record(&mut tx, &event).await?;
    // Stage 3: publishing/sharing a node is a social activity.
    // Going Private records nothing — and feed reads re-evaluate
    // visibility live, so earlier activities hide themselves.
    if mode != SharingMode::Private && node.mode != mode {
        crate::services::feed::record(
            &mut tx,
            &crate::services::feed::NewActivity::new(
                &actor.user_id,
                crate::services::feed::ActivityType::FileShared,
            )
            .target(node_kind, node_id)
            .node(node_kind, node_id)
            .details(json!({ "sharing_mode": mode.as_str() })),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(mode)
}

/// Promote a private node to `selected` when a grant or link share
/// is created on it, preserving the pre-Stage-1 sharing flow. A
/// no-op for nodes already selected/public. Called by the grants and
/// shares services inside their own transactions is not possible
/// (separate pool), so this runs as its own statement immediately
/// after creation; a crash between the two leaves a private node
/// with an inert grant, never an over-shared one.
pub async fn promote_private_to_selected(db: &Db, node_kind: &str, node_id: &str) -> AppResult<()> {
    match node_kind {
        "file" => {
            sqlx::query(
                "UPDATE files SET sharing_mode = 'selected' \
                 WHERE id = ? AND sharing_mode = 'private'",
            )
            .bind(node_id)
            .execute(db.pool())
            .await?;
        }
        "folder" => {
            sqlx::query(
                "UPDATE folders SET sharing_mode = 'selected' \
                 WHERE id = ? AND sharing_mode = 'private'",
            )
            .bind(node_id)
            .execute(db.pool())
            .await?;
        }
        _ => return Err(AppError::validation_failed("share.invalid_node_kind")),
    }
    Ok(())
}

/// Client-supplied rule body.
#[derive(Debug, Clone, Deserialize)]
pub struct SetRuleRequest {
    /// `user` | `library` | `public`.
    pub subject_kind: String,
    /// User id / library id; omitted or empty for `public`.
    #[serde(default)]
    pub subject_id: String,
    /// Capability string (see [`Capability`]).
    pub capability: String,
    /// `allow` | `deny`.
    pub effect: String,
}

/// Create or replace one permission rule. Owner or admin only.
pub async fn set_rule(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    node_id: &str,
    req: &SetRuleRequest,
) -> AppResult<PermissionRule> {
    let subject_kind = SubjectKind::from_db_value(&req.subject_kind)?;
    let capability = Capability::from_db_value(&req.capability)?;
    let effect = Effect::from_db_value(&req.effect)?;
    let subject_id = match subject_kind {
        SubjectKind::Public => String::new(),
        _ if req.subject_id.trim().is_empty() => {
            return Err(AppError::validation_failed("sharing.subject_required"));
        }
        _ => req.subject_id.clone(),
    };
    let (node_kind, node) = resolve_node(db, node_id).await?.ok_or(AppError::NotFound)?;
    require_owner_or_admin(actor, &node)?;
    let rule = PermissionRule {
        id: Id::new().to_string(),
        node_kind: node_kind.to_string(),
        node_id: node_id.to_string(),
        subject_kind,
        subject_id,
        capability,
        effect,
        created_by: actor.user_id.clone(),
        created_at: now_epoch_ms(),
    };
    let event = sharing_event(
        db,
        actor,
        meta,
        "share.permission_granted",
        node_kind,
        node_id,
        json!({
            "subject_kind": subject_kind.as_str(),
            "subject_id": rule.subject_id,
            "capability": capability.as_str(),
            "effect": effect.as_str(),
        }),
    )
    .await?;
    let mut tx = db.pool().begin().await?;
    sqlx::query(
        "INSERT INTO permission_rules \
         (id, node_kind, node_id, subject_kind, subject_id, capability, effect, created_by, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT(node_kind, node_id, subject_kind, subject_id, capability) \
         DO UPDATE SET effect = excluded.effect, created_by = excluded.created_by",
    )
    .bind(&rule.id)
    .bind(&rule.node_kind)
    .bind(&rule.node_id)
    .bind(subject_kind.as_str())
    .bind(&rule.subject_id)
    .bind(capability.as_str())
    .bind(effect.as_str())
    .bind(&rule.created_by)
    .bind(rule.created_at)
    .execute(&mut *tx)
    .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(rule)
}

/// Remove one permission rule by id. Owner or admin only.
pub async fn remove_rule(
    db: &Db,
    actor: &Actor,
    meta: &RequestMeta,
    rule_id: &str,
) -> AppResult<()> {
    let row: Option<(String, String, String, String, String)> = sqlx::query_as(
        "SELECT node_kind, node_id, subject_kind, subject_id, capability \
         FROM permission_rules WHERE id = ?",
    )
    .bind(rule_id)
    .fetch_optional(db.pool())
    .await?;
    let (node_kind, node_id, subject_kind, subject_id, capability) =
        row.ok_or(AppError::NotFound)?;
    let node = load_node_facts(db, &node_kind, &node_id)
        .await?
        .ok_or(AppError::NotFound)?;
    require_owner_or_admin(actor, &node)?;
    let event = sharing_event(
        db,
        actor,
        meta,
        "share.permission_revoked",
        &node_kind,
        &node_id,
        json!({
            "subject_kind": subject_kind,
            "subject_id": subject_id,
            "capability": capability,
        }),
    )
    .await?;
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM permission_rules WHERE id = ?")
        .bind(rule_id)
        .execute(&mut *tx)
        .await?;
    audit_record(&mut tx, &event).await?;
    tx.commit().await?;
    Ok(())
}

/// List a node's permission rules. Owner or admin only (rules reveal
/// who a node is shared with).
pub async fn list_rules(db: &Db, actor: &Actor, node_id: &str) -> AppResult<Vec<PermissionRule>> {
    let (node_kind, node) = resolve_node(db, node_id).await?.ok_or(AppError::NotFound)?;
    require_owner_or_admin(actor, &node)?;
    let rows: Vec<(String, String, String, String, String, String, i64)> = sqlx::query_as(
        "SELECT id, subject_kind, subject_id, capability, effect, created_by, created_at \
         FROM permission_rules WHERE node_kind = ? AND node_id = ? ORDER BY created_at ASC",
    )
    .bind(node_kind)
    .bind(node_id)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter()
        .map(
            |(id, subject_kind, subject_id, capability, effect, created_by, created_at)| {
                Ok(PermissionRule {
                    id,
                    node_kind: node_kind.to_string(),
                    node_id: node_id.to_string(),
                    subject_kind: SubjectKind::from_db_value(&subject_kind)?,
                    subject_id,
                    capability: Capability::from_db_value(&capability)?,
                    effect: Effect::from_db_value(&effect)?,
                    created_by,
                    created_at,
                })
            },
        )
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    fn facts(mode: SharingMode) -> AccessFacts {
        AccessFacts {
            mode,
            is_blocked: false,
            is_deleted: false,
            is_owner: false,
            is_admin: false,
            is_authenticated: true,
            grant_role: None,
            rules: Vec::new(),
            library_read: false,
            user_blocked: false,
            owner_suspended: false,
        }
    }

    #[test]
    fn private_denies_everyone_except_owner_admin_and_grantees() {
        let mut f = facts(SharingMode::Private);
        f.rules = vec![(Capability::Read, Effect::Allow)];
        // Rules do not pierce Private.
        assert!(!evaluate(&f, Capability::Read));
        // A recipient grant is an explicit sharing decision and
        // stays live (inherited folder grants cover files whose
        // own mode was never set).
        f.grant_role = Some(GrantRole::Editor);
        assert!(evaluate(&f, Capability::Read));
        assert!(evaluate(&f, Capability::Download));
        // Authenticated grantee is a reader: comment by default.
        assert!(evaluate(&f, Capability::Comment));
        f.rules = vec![(Capability::Comment, Effect::Deny)];
        assert!(!evaluate(&f, Capability::Comment));
        f.rules = Vec::new();
        f.grant_role = None;
        f.is_owner = true;
        assert!(evaluate(&f, Capability::Read));
        f.is_owner = false;
        f.is_admin = true;
        assert!(evaluate(&f, Capability::Download));
    }

    #[test]
    fn blocked_denies_owner_but_not_admin() {
        let mut f = facts(SharingMode::Public);
        f.is_blocked = true;
        f.is_owner = true;
        assert!(!evaluate(&f, Capability::Read));
        f.is_admin = true;
        assert!(evaluate(&f, Capability::Read));
    }

    #[test]
    fn trashed_denies_everyone() {
        let mut f = facts(SharingMode::Public);
        f.is_deleted = true;
        f.is_admin = true;
        assert!(!evaluate(&f, Capability::Read));
    }

    #[test]
    fn public_reads_for_anonymous_but_download_needs_an_allow() {
        let mut f = facts(SharingMode::Public);
        f.is_authenticated = false;
        assert!(evaluate(&f, Capability::Read));
        assert!(!evaluate(&f, Capability::Download));
        // Explicit public allow rule grants download.
        f.rules = vec![(Capability::Download, Effect::Allow)];
        assert!(evaluate(&f, Capability::Download));
    }

    #[test]
    fn selected_needs_grant_or_rule() {
        let mut f = facts(SharingMode::Selected);
        assert!(!evaluate(&f, Capability::Read));
        f.grant_role = Some(GrantRole::Viewer);
        assert!(evaluate(&f, Capability::Read));
        assert!(evaluate(&f, Capability::Download));
        // Reader default (§2.12): a grantee may broadcast/debate
        // around content they can read, unless explicitly denied.
        assert!(evaluate(&f, Capability::Broadcast));
        assert!(evaluate(&f, Capability::Debate));
        f.rules = vec![(Capability::Debate, Effect::Deny)];
        assert!(!evaluate(&f, Capability::Debate));
        // Share never follows read; Print follows download.
        assert!(!evaluate(&f, Capability::Share));
        assert!(evaluate(&f, Capability::Print));
    }

    #[test]
    fn allow_overrides_deny_across_sources() {
        // Plan §5.5 example shape: denies everywhere, one allow wins.
        let mut f = facts(SharingMode::Selected);
        f.rules = vec![
            (Capability::Download, Effect::Deny),
            (Capability::Download, Effect::Deny),
            (Capability::Download, Effect::Allow),
        ];
        assert!(evaluate(&f, Capability::Download));
        // Deny alone (and No Rule) both end at deny.
        f.rules = vec![(Capability::Download, Effect::Deny)];
        assert!(!evaluate(&f, Capability::Download));
        f.rules = Vec::new();
        assert!(!evaluate(&f, Capability::Download));
        // A grant allow also wins over a deny rule.
        f.grant_role = Some(GrantRole::Viewer);
        f.rules = vec![(Capability::Download, Effect::Deny)];
        assert!(evaluate(&f, Capability::Download));
    }

    #[test]
    fn library_membership_grants_read_not_download() {
        let mut f = facts(SharingMode::Selected);
        f.library_read = true;
        assert!(evaluate(&f, Capability::Read));
        assert!(!evaluate(&f, Capability::Download));
        // An explicit library-subject allow rule adds download.
        f.rules = vec![(Capability::Download, Effect::Allow)];
        assert!(evaluate(&f, Capability::Download));
        // Private is never pierced by library membership.
        f.mode = SharingMode::Private;
        assert!(!evaluate(&f, Capability::Read));
    }

    #[test]
    fn capability_matrix_defaults_and_overrides() {
        // Public + authenticated reader: interact yes, share/print/
        // download no (No Rule is not Deny — defaults decide).
        let f = facts(SharingMode::Public);
        for cap in [
            Capability::Read,
            Capability::Comment,
            Capability::Broadcast,
            Capability::Debate,
        ] {
            assert!(evaluate(&f, cap), "{cap:?}");
        }
        for cap in [Capability::Download, Capability::Share, Capability::Print] {
            assert!(!evaluate(&f, cap), "{cap:?}");
        }
        // Anonymous public: read only, even with public allows.
        let mut anon = facts(SharingMode::Public);
        anon.is_authenticated = false;
        anon.rules = vec![
            (Capability::Comment, Effect::Allow),
            (Capability::Share, Effect::Allow),
        ];
        assert!(evaluate(&anon, Capability::Read));
        assert!(!evaluate(&anon, Capability::Comment));
        assert!(!evaluate(&anon, Capability::Share));
        // Library member (Selected + library_read): reader defaults.
        let mut member = facts(SharingMode::Selected);
        member.library_read = true;
        assert!(evaluate(&member, Capability::Comment));
        assert!(!evaluate(&member, Capability::Download));
        // Former member / non-member: library_read gone, all denied.
        member.library_read = false;
        for cap in Capability::all() {
            assert!(!evaluate(&member, cap), "{cap:?}");
        }
        // Deny overrides default; Allow overrides Deny.
        let mut denied = facts(SharingMode::Public);
        denied.rules = vec![(Capability::Comment, Effect::Deny)];
        assert!(!evaluate(&denied, Capability::Comment));
        denied.rules.push((Capability::Comment, Effect::Allow));
        assert!(evaluate(&denied, Capability::Comment));
        // Explicit Share/Print allows extend beyond defaults;
        // Download allow implies Print, Print deny removes it.
        let mut ext = facts(SharingMode::Selected);
        ext.rules = vec![
            (Capability::Read, Effect::Allow),
            (Capability::Share, Effect::Allow),
            (Capability::Download, Effect::Allow),
        ];
        assert!(evaluate(&ext, Capability::Share));
        assert!(evaluate(&ext, Capability::Print));
        ext.rules.push((Capability::Print, Effect::Deny));
        assert!(!evaluate(&ext, Capability::Print));
        // Blocked user / suspended owner: highest priority.
        let mut blocked = facts(SharingMode::Public);
        blocked.user_blocked = true;
        blocked.rules = vec![(Capability::Comment, Effect::Allow)];
        assert!(!evaluate(&blocked, Capability::Read));
        assert!(!evaluate(&blocked, Capability::Comment));
        blocked.user_blocked = false;
        blocked.owner_suspended = true;
        assert!(!evaluate(&blocked, Capability::Read));
    }

    #[test]
    fn capability_strings_round_trip() {
        for cap in Capability::all() {
            assert_eq!(Capability::from_db_value(cap.as_str()).expect("cap"), cap);
        }
        for mode in SharingMode::all() {
            assert_eq!(
                SharingMode::from_db_value(mode.as_str()).expect("mode"),
                mode
            );
        }
        assert!(Capability::from_db_value("edit").is_err());
        assert!(SharingMode::from_db_value("friends").is_err());
    }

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

    async fn seed(db: &Db) {
        for user in ["owner-1", "other-1"] {
            sqlx::query(
                "INSERT INTO users (id, email, password_hash, display_name, created_at, updated_at) \
                 VALUES (?, ?, 'x', 'Test', 0, 0)",
            )
            .bind(user)
            .bind(format!("{user}@example.invalid"))
            .execute(db.pool())
            .await
            .expect("seed user");
        }
        sqlx::query(
            "INSERT INTO folders (id, parent_id, owner_id, name, version, is_deleted, created_at, updated_at) \
             VALUES ('root-1', NULL, 'owner-1', 'Drive', 1, 0, 0, 0)",
        )
        .execute(db.pool())
        .await
        .expect("seed folder");
        sqlx::query(
            "INSERT INTO files (id, folder_id, owner_id, name, category, is_deleted, created_at, updated_at) \
             VALUES ('file-1', 'root-1', 'owner-1', 'notes.txt', 'other', 0, 0, 0)",
        )
        .execute(db.pool())
        .await
        .expect("seed file");
    }

    #[tokio::test]
    async fn db_backed_can_follows_mode_grant_and_rules() {
        let db = test_db().await;
        seed(&db).await;
        let owner = Actor::new("owner-1", false);
        let other = Actor::new("other-1", false);
        let meta = RequestMeta::default();

        // Default private: owner yes, other no, anonymous no.
        assert!(
            can(&db, Some(&owner), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, None, "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );

        // Public: anonymous read yes, download no until a rule allows.
        set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Public)
            .await
            .expect("set public");
        assert!(
            can(&db, None, "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, None, "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        set_rule(
            &db,
            &owner,
            &meta,
            "file-1",
            &SetRuleRequest {
                subject_kind: "public".to_string(),
                subject_id: String::new(),
                capability: "download".to_string(),
                effect: "allow".to_string(),
            },
        )
        .await
        .expect("public download rule");
        assert!(
            can(&db, None, "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );

        // Selected + direct user rule; removal revokes immediately.
        set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Selected)
            .await
            .expect("set selected");
        assert!(
            !can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        let rule = set_rule(
            &db,
            &owner,
            &meta,
            "file-1",
            &SetRuleRequest {
                subject_kind: "user".to_string(),
                subject_id: "other-1".to_string(),
                capability: "read".to_string(),
                effect: "allow".to_string(),
            },
        )
        .await
        .expect("user read rule");
        assert!(
            can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, Some(&other), "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        remove_rule(&db, &owner, &meta, &rule.id)
            .await
            .expect("remove rule");
        assert!(
            !can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );

        // Non-owner cannot change mode or rules.
        assert!(
            set_sharing_mode(&db, &other, &meta, "file-1", SharingMode::Public)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn download_is_separate_from_read() {
        let db = test_db().await;
        seed(&db).await;
        let owner = Actor::new("owner-1", false);
        let other = Actor::new("other-1", false);
        let meta = RequestMeta::default();
        // Public: anyone reads, nobody downloads without an allow.
        set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Public)
            .await
            .expect("public");
        assert!(
            can(&db, None, "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, None, "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, Some(&other), "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        // An explicit download allow for one user does not leak to
        // anonymous or to other users.
        set_rule(
            &db,
            &owner,
            &meta,
            "file-1",
            &SetRuleRequest {
                subject_kind: "user".to_string(),
                subject_id: "other-1".to_string(),
                capability: "download".to_string(),
                effect: "allow".to_string(),
            },
        )
        .await
        .expect("rule");
        assert!(
            can(&db, Some(&other), "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        assert!(
            !can(&db, None, "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        // Blocked denies even the owner; admin keeps access for
        // moderation.
        sqlx::query("UPDATE files SET is_blocked = 1 WHERE id = 'file-1'")
            .execute(db.pool())
            .await
            .expect("block");
        assert!(
            !can(&db, Some(&owner), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        let admin = Actor::new("admin-1", true);
        assert!(
            can(&db, Some(&admin), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
    }

    #[tokio::test]
    async fn grant_promotion_and_private_inertness() {
        let db = test_db().await;
        seed(&db).await;
        let owner = Actor::new("owner-1", false);
        let other = Actor::new("other-1", false);
        let meta = RequestMeta::default();
        sqlx::query(
            "INSERT INTO grants (id, node_kind, node_id, grantee_user_id, role, granted_by, created_at) \
             VALUES ('grant-1', 'file', 'file-1', 'other-1', 'viewer', 'owner-1', 0)",
        )
        .execute(db.pool())
        .await
        .expect("seed grant");
        // A recipient grant stays live even in Private mode (it is
        // an explicit sharing decision; Private blocks public,
        // rules, library subjects and links).
        assert!(
            can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        // Promotion (what grant creation does) marks it Selected.
        promote_private_to_selected(&db, "file", "file-1")
            .await
            .expect("promote");
        assert!(
            can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            can(&db, Some(&other), "file", "file-1", Capability::Download)
                .await
                .expect("can")
        );
        // Back to private: links go inert, the grant stays live.
        set_sharing_mode(&db, &owner, &meta, "file-1", SharingMode::Private)
            .await
            .expect("set private");
        assert!(
            can(&db, Some(&other), "file", "file-1", Capability::Read)
                .await
                .expect("can")
        );
        assert!(
            !node_link_accessible(&db, "file", "file-1")
                .await
                .expect("link")
        );
    }
}
