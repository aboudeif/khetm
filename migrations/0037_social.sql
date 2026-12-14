-- 0037_social: Khetm Stage 2 profiles & follows (master plan §4.1,
-- §4.5). Public profile fields extend `users`; `follows` is the
-- follow graph over users, libraries and files.
--
-- Following is always open (no approval) and never grants access:
-- the permission engine never consults this table. Following a file
-- requires already being able to read it (service-enforced), so the
-- graph cannot be used as an existence oracle for private content.
--
-- Reversible: drop `follows` and the two profile columns.
ALTER TABLE users ADD COLUMN bio TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN website TEXT NOT NULL DEFAULT '';

CREATE TABLE IF NOT EXISTS follows (
    follower_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('user', 'library', 'file')),
    target_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (follower_id, target_kind, target_id)
);

CREATE INDEX IF NOT EXISTS idx_follows_target
    ON follows (target_kind, target_id);
CREATE INDEX IF NOT EXISTS idx_follows_follower
    ON follows (follower_id, target_kind, created_at);
