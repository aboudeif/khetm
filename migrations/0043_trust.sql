-- 0043_trust: Khetm Stage 4 reports, moderation, user blocking
-- (master plan §10, §12 launch readiness; design contract in
-- docs/architecture/trust.md).
--
-- Reports are the intake for copyright/content complaints;
-- moderation_actions is the auditable record of what a moderator
-- did (dismiss / restrict / unrestrict / remove / restore), with
-- or without a originating report. Restriction wires into the
-- existing blocked state: files/folders already have is_blocked
-- (permission engine denies everyone but admins); libraries gain
-- the same column here, enforced in library visibility, feed,
-- search, and library-derived read grants — restricted content
-- cannot bypass checks (Stage 4 acceptance).
--
-- User blocking is mutual invisibility + interaction denial: the
-- permission engine denies content access across a block in
-- either direction (admins excepted), follows/comments/reactions
-- across a block are rejected, and feeds/search hide blocked
-- actors. Blocking never deletes existing content or follows.
--
-- Moderation/copyright dispute procedure is unresolved decision
-- #10: these tables build the mechanism (queue, actions, audit);
-- policy (who moderates, timelines, appeals) is Abdallah's call.
--
-- Reversible: drop the three tables and libraries.is_blocked.
CREATE TABLE IF NOT EXISTS reports (
    id TEXT PRIMARY KEY,
    reporter_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL CHECK (target_kind IN (
        'file', 'folder', 'library', 'user', 'post',
        'live_session', 'debate', 'contribution')),
    target_id TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN (
        'copyright', 'abuse', 'spam', 'privacy', 'other')),
    details TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'dismissed', 'actioned')),
    resolved_by TEXT REFERENCES users (id) ON DELETE SET NULL,
    resolved_at INTEGER,
    resolution_note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_reports_status
    ON reports (status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_reports_target
    ON reports (target_kind, target_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_reports_reporter
    ON reports (reporter_id, created_at DESC);

CREATE TABLE IF NOT EXISTS moderation_actions (
    id TEXT PRIMARY KEY,
    report_id TEXT REFERENCES reports (id) ON DELETE SET NULL,
    moderator_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN (
        'dismiss', 'restrict', 'unrestrict', 'remove', 'restore')),
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_moderation_actions_target
    ON moderation_actions (target_kind, target_id, created_at DESC);

CREATE TABLE IF NOT EXISTS user_blocks (
    blocker_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    blocked_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (blocker_id, blocked_id),
    CHECK (blocker_id <> blocked_id)
);

CREATE INDEX IF NOT EXISTS idx_user_blocks_blocked
    ON user_blocks (blocked_id, blocker_id);

ALTER TABLE libraries ADD COLUMN is_blocked INTEGER NOT NULL DEFAULT 0;
