-- 0039_social_activities: Khetm Stage 3 unified social activity
-- model (master plan §8.5; design contract in
-- docs/architecture/feed.md).
--
-- One row per social action, written in the same transaction as the
-- mutation it describes. Walls (personal / library / discover /
-- following) are query-time presentations over this single table —
-- an activity is never duplicated per wall (§8.7).
--
-- This is deliberately separate from `activity_events`, the
-- append-only security audit log: audit events (failed uploads,
-- password changes, permission evaluations, internal failures) never
-- become social activities, and social activities carry no audit
-- payload (no IPs, user agents, or metadata diffs).
--
-- Visibility is NOT stored as a verdict: feed queries re-evaluate
-- the target's current visibility through the permission engine, so
-- making content private, revoking a grant, or leaving a library
-- hides past activities from newly-unauthorized viewers immediately.
-- The columns below are the anchors that evaluation needs:
--   target_kind/target_id  the entity the action is about
--   library_id             library context, when any (FK cascade:
--                          deleting a library removes its activities)
--   node_kind/node_id      related file/folder, when any
-- `details` holds small display facts only (e.g. the sharing mode a
-- file was shared with) — never file names or content, so a stale
-- row cannot leak metadata after access is revoked.
--
-- Activity types for Stage 4 (live_started, debate_started,
-- contribution_created) are in the CHECK now so the feed category
-- contract is stable; nothing produces them yet.
--
-- Reversible: drop the table; no existing table is altered.
CREATE TABLE IF NOT EXISTS social_activities (
    id TEXT PRIMARY KEY,
    actor_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    activity_type TEXT NOT NULL CHECK (activity_type IN (
        'post_created', 'library_created', 'library_joined',
        'library_content_added', 'file_shared', 'follow_created',
        'live_started', 'debate_started', 'contribution_created')),
    target_kind TEXT CHECK (target_kind IN (
        'post', 'library', 'file', 'folder', 'user',
        'live_session', 'debate', 'contribution')),
    target_id TEXT,
    library_id TEXT REFERENCES libraries (id) ON DELETE CASCADE,
    node_kind TEXT CHECK (node_kind IN ('file', 'folder')),
    node_id TEXT,
    details TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL
);

-- Feed scans are newest-first with a (created_at, id) cursor.
CREATE INDEX IF NOT EXISTS idx_social_activities_feed
    ON social_activities (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_social_activities_actor
    ON social_activities (actor_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_social_activities_library
    ON social_activities (library_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_social_activities_target
    ON social_activities (target_kind, target_id);
CREATE INDEX IF NOT EXISTS idx_social_activities_node
    ON social_activities (node_kind, node_id);

-- Backfill from Stage 1/2 entities so discovery works on existing
-- data (acceptance: useful with zero follows). Deterministic ids
-- ('bf-…') make the backfill idempotent under INSERT OR IGNORE.
-- Visibility is still evaluated live at read time, so backfilling a
-- Selected file's reference or a members-only library's creation
-- leaks nothing: unauthorized viewers never see the row.
INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-post-' || p.id, p.author_id, 'post_created', 'post', p.id,
       CASE WHEN p.node_kind = 'library'
                 AND EXISTS (SELECT 1 FROM libraries l WHERE l.id = p.node_id)
            THEN p.node_id END,
       CASE WHEN p.node_kind IN ('file', 'folder') THEN p.node_kind END,
       CASE WHEN p.node_kind IN ('file', 'folder') THEN p.node_id END,
       '{"backfill":true}', p.created_at
FROM posts p
WHERE p.deleted_at IS NULL;

INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-library-' || l.id, l.owner_id, 'library_created',
       'library', l.id, l.id, NULL, NULL, '{"backfill":true}',
       l.created_at
FROM libraries l;

-- Non-owner memberships only: the owner's membership row is the
-- creation itself, already covered above.
INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-join-' || m.library_id || '-' || m.user_id, m.user_id,
       'library_joined', 'library', m.library_id, m.library_id,
       NULL, NULL, '{"backfill":true}', m.joined_at
FROM library_members m
JOIN libraries l ON l.id = m.library_id
WHERE l.owner_id <> m.user_id;

INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-ref-' || r.id, r.added_by, 'library_content_added',
       r.node_kind, r.node_id, r.library_id, r.node_kind, r.node_id,
       '{"backfill":true}', r.created_at
FROM library_content_references r;

INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-follow-' || f.follower_id || '-' || f.target_kind || '-'
           || f.target_id,
       f.follower_id, 'follow_created', f.target_kind, f.target_id,
       CASE WHEN f.target_kind = 'library'
                 AND EXISTS (SELECT 1 FROM libraries l WHERE l.id = f.target_id)
            THEN f.target_id END,
       CASE WHEN f.target_kind = 'file' THEN 'file' END,
       CASE WHEN f.target_kind = 'file' THEN f.target_id END,
       '{"backfill":true}', f.created_at
FROM follows f;

-- Currently-public nodes: one "shared" activity each, timestamped
-- at the node's last update (the exact publication moment is not
-- recorded anywhere; updated_at is the honest approximation).
INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-shared-file-' || f.id, f.owner_id, 'file_shared',
       'file', f.id, NULL, 'file', f.id,
       '{"sharing_mode":"public","backfill":true}', f.updated_at
FROM files f
WHERE f.sharing_mode = 'public' AND f.is_deleted = 0 AND f.is_blocked = 0;

INSERT OR IGNORE INTO social_activities
    (id, actor_id, activity_type, target_kind, target_id,
     library_id, node_kind, node_id, details, created_at)
SELECT 'bf-shared-folder-' || fo.id, fo.owner_id, 'file_shared',
       'folder', fo.id, NULL, 'folder', fo.id,
       '{"sharing_mode":"public","backfill":true}', fo.updated_at
FROM folders fo
WHERE fo.sharing_mode = 'public' AND fo.is_deleted = 0 AND fo.is_blocked = 0;
