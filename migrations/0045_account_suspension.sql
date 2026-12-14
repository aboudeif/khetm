-- 0045_account_suspension: moderation account suspension (gap
-- closure after Stage 4; master plan §10, decision #10 mechanism).
--
-- A suspended user cannot authenticate (login, session, API JWT and
-- API key all check the flag in AuthService) and their existing web
-- sessions are revoked at suspension time. Their content is hidden
-- from other users through the permission engine (owner-suspended
-- fact) and social surfaces, but nothing is deleted: unsuspension
-- restores access exactly. Admins and the acting moderator cannot
-- be suspended (enforced in the trust service).
--
-- moderation_actions is rebuilt to admit 'suspend' / 'unsuspend'
-- actions so user-target moderation is recorded like every other
-- action. Rows are copied verbatim.
--
-- Reversible: drop the three users columns; rebuild
-- moderation_actions with the original CHECK (suspend rows would
-- need mapping back to 'restrict' first).
ALTER TABLE users ADD COLUMN suspended_at INTEGER;
ALTER TABLE users ADD COLUMN suspended_by TEXT;
ALTER TABLE users ADD COLUMN suspension_reason TEXT NOT NULL DEFAULT '';

CREATE TABLE moderation_actions_new (
    id TEXT PRIMARY KEY,
    report_id TEXT REFERENCES reports (id) ON DELETE SET NULL,
    moderator_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN (
        'dismiss', 'restrict', 'unrestrict', 'remove', 'restore',
        'suspend', 'unsuspend')),
    target_kind TEXT NOT NULL,
    target_id TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

INSERT INTO moderation_actions_new
    (id, report_id, moderator_id, action, target_kind, target_id, note, created_at)
SELECT id, report_id, moderator_id, action, target_kind, target_id, note, created_at
FROM moderation_actions;

DROP TABLE moderation_actions;
ALTER TABLE moderation_actions_new RENAME TO moderation_actions;

CREATE INDEX IF NOT EXISTS idx_moderation_actions_target
    ON moderation_actions (target_kind, target_id, created_at DESC);
