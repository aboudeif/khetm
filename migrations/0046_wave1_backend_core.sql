-- no-transaction
-- 0046_wave1_backend_core: Khetm production-ready Wave 1 (backend core).
--
-- * notifications: social kinds (B-09) with actor + generic target
--   (target_kind/target_id) for permission-respecting navigation.
--   file_id/folder_id become plain nullable context columns; social
--   notifications carry neither. Kind strings are data mirrored by
--   NOTIFICATION_KINDS in services/notifications.rs.
-- * reports: wider target kinds (comments, live messages, debate
--   arguments) and structured copyright-complaint intake fields
--   (§2.19). A rights/copyright claim is recorded as a claim, never
--   as proof of ownership.
-- * moderation_appeals: appeal intake + decision record (§2.19).
-- * moderation_actions: appeal decision actions admitted.
-- * files.page_count: document page count when extraction knows it
--   (B-07 AttachmentView); NULL = unknown, never fabricated.
--
-- Table rebuilds follow the documented SQLite procedure (as in
-- 0028/0045): foreign_keys OFF, explicit BEGIN/COMMIT, copy, rename.
PRAGMA foreign_keys = OFF;

BEGIN;

CREATE TABLE notifications_new (
    id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN (
        'comment.reply', 'comment.mention', 'comment.top_level',
        'share.granted', 'social.follow', 'post.comment',
        'post.reaction', 'library.invitation', 'library.join_request',
        'library.membership', 'live.started', 'debate.started',
        'debate.argument', 'contribution.created',
        'moderation.outcome', 'moderation.appeal')),
    file_id TEXT REFERENCES files (id) ON DELETE CASCADE,
    folder_id TEXT REFERENCES folders (id) ON DELETE CASCADE,
    comment_id TEXT REFERENCES comments (id) ON DELETE CASCADE,
    actor_id TEXT REFERENCES users (id) ON DELETE SET NULL,
    target_kind TEXT,
    target_id TEXT,
    is_read INTEGER NOT NULL DEFAULT 0 CHECK (is_read IN (0, 1)),
    created_at INTEGER NOT NULL
);

INSERT INTO notifications_new
    (id, user_id, kind, file_id, folder_id, comment_id, actor_id,
     target_kind, target_id, is_read, created_at)
SELECT id, user_id, kind, file_id, folder_id, comment_id, NULL,
       CASE WHEN file_id IS NOT NULL THEN 'file'
            WHEN folder_id IS NOT NULL THEN 'folder' END,
       COALESCE(file_id, folder_id), is_read, created_at
FROM notifications;

DROP TABLE notifications;
ALTER TABLE notifications_new RENAME TO notifications;

CREATE INDEX idx_notifications_user_created
    ON notifications (user_id, created_at DESC, id DESC);
CREATE INDEX idx_notifications_user_unread
    ON notifications (user_id, is_read, created_at DESC, id DESC);
CREATE INDEX idx_notifications_target
    ON notifications (target_kind, target_id);

CREATE TABLE reports_new (
    id TEXT PRIMARY KEY,
    reporter_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL CHECK (target_kind IN (
        'file', 'folder', 'library', 'user', 'post', 'post_comment',
        'comment', 'live_session', 'live_message', 'debate',
        'debate_argument', 'contribution')),
    target_id TEXT NOT NULL,
    category TEXT NOT NULL CHECK (category IN (
        'copyright', 'abuse', 'spam', 'privacy', 'other')),
    details TEXT NOT NULL DEFAULT '',
    -- Structured copyright intake (category = 'copyright'); empty
    -- for other categories. Claimant contact is moderation-only
    -- data and is never exposed to the reported user.
    claimant_name TEXT,
    claimant_contact TEXT,
    original_work TEXT,
    evidence_url TEXT,
    status TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'dismissed', 'actioned')),
    resolved_by TEXT REFERENCES users (id) ON DELETE SET NULL,
    resolved_at INTEGER,
    resolution_note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

INSERT INTO reports_new
    (id, reporter_id, target_kind, target_id, category, details,
     status, resolved_by, resolved_at, resolution_note,
     created_at, updated_at)
SELECT id, reporter_id, target_kind, target_id, category, details,
       status, resolved_by, resolved_at, resolution_note,
       created_at, updated_at
FROM reports;

DROP TABLE reports;
ALTER TABLE reports_new RENAME TO reports;

CREATE INDEX idx_reports_status ON reports (status, created_at DESC, id DESC);
CREATE INDEX idx_reports_target
    ON reports (target_kind, target_id, created_at DESC);
CREATE INDEX idx_reports_reporter
    ON reports (reporter_id, created_at DESC, id DESC);

CREATE TABLE moderation_actions_new (
    id TEXT PRIMARY KEY,
    report_id TEXT REFERENCES reports (id) ON DELETE SET NULL,
    moderator_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN (
        'dismiss', 'restrict', 'unrestrict', 'remove', 'restore',
        'suspend', 'unsuspend', 'appeal_approved', 'appeal_rejected')),
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

INSERT INTO moderation_actions_new
    (id, report_id, moderator_id, action, target_kind, target_id,
     note, created_at)
SELECT id, report_id, moderator_id, action, target_kind, target_id,
       note, created_at
FROM moderation_actions;

DROP TABLE moderation_actions;
ALTER TABLE moderation_actions_new RENAME TO moderation_actions;

CREATE INDEX idx_moderation_actions_target
    ON moderation_actions (target_kind, target_id, created_at DESC, id DESC);
CREATE INDEX idx_moderation_actions_recent
    ON moderation_actions (created_at DESC, id DESC);

CREATE TABLE IF NOT EXISTS moderation_appeals (
    id TEXT PRIMARY KEY,
    appellant_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    report_id TEXT REFERENCES reports (id) ON DELETE SET NULL,
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'open'
        CHECK (status IN ('open', 'approved', 'rejected')),
    decided_by TEXT REFERENCES users (id) ON DELETE SET NULL,
    decided_at INTEGER,
    decision_note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_moderation_appeals_status
    ON moderation_appeals (status, created_at DESC, id DESC);
CREATE INDEX idx_moderation_appeals_appellant
    ON moderation_appeals (appellant_id, created_at DESC, id DESC);
CREATE INDEX idx_moderation_appeals_target
    ON moderation_appeals (target_kind, target_id, created_at DESC);

ALTER TABLE files ADD COLUMN page_count INTEGER;

-- Pagination/scale indexes for Wave 1 cursor lists (B-08).
CREATE INDEX IF NOT EXISTS idx_post_comments_post_recent
    ON post_comments (post_id, created_at, id);
CREATE INDEX IF NOT EXISTS idx_live_sessions_recent
    ON live_sessions (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_live_messages_session_recent
    ON live_messages (session_id, created_at, id);
CREATE INDEX IF NOT EXISTS idx_debates_recent
    ON debates (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_debate_arguments_debate_recent
    ON debate_arguments (debate_id, created_at, id);
CREATE INDEX IF NOT EXISTS idx_contributions_recent
    ON contributions (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_libraries_recent
    ON libraries (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_follows_follower_recent
    ON follows (follower_id, created_at DESC, target_id DESC);
CREATE INDEX IF NOT EXISTS idx_follows_target_recent
    ON follows (target_kind, target_id, created_at DESC, follower_id DESC);
CREATE INDEX IF NOT EXISTS idx_library_members_library
    ON library_members (library_id, joined_at DESC, user_id DESC);
CREATE INDEX IF NOT EXISTS idx_post_attachments_file
    ON post_attachments (file_id, post_id);

COMMIT;

PRAGMA foreign_keys = ON;
