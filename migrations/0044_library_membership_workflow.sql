-- 0044_library_membership_workflow: approval + invitation membership
-- workflows (gap closure after Stage 4; master plan §4.3/§4.4,
-- unresolved decision #1 mechanism).
--
-- `approval` libraries collect join requests that the owner or a
-- whole-library responsible approves/rejects. `invitation` libraries
-- (and, by documented default, any library whose managers invite)
-- admit members through invitations the invitee accepts/declines.
-- One pending request/invitation per (library, user) is enforced by
-- partial unique indexes; decided rows stay as history.
--
-- `libraries.cover_blob_owner_id` records which user's blob row holds
-- the cover refcount (cover upload follows the avatar pattern, where
-- bytes live in the blob store and the row is per-user), so replacing
-- or removing a cover releases exactly the right reference even after
-- an ownership transfer.
--
-- Reversible: drop the two tables and the added column.
CREATE TABLE IF NOT EXISTS library_join_requests (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    message TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'approved', 'rejected', 'cancelled')),
    created_at INTEGER NOT NULL,
    decided_by TEXT REFERENCES users (id) ON DELETE SET NULL,
    decided_at INTEGER
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_library_join_req_pending_unique
    ON library_join_requests (library_id, user_id)
    WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_library_join_req_library
    ON library_join_requests (library_id, status, created_at);
CREATE INDEX IF NOT EXISTS idx_library_join_req_user
    ON library_join_requests (user_id, status);

CREATE TABLE IF NOT EXISTS library_invitations (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    invited_by TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    status TEXT NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending', 'accepted', 'declined', 'revoked')),
    created_at INTEGER NOT NULL,
    responded_at INTEGER
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_library_invite_pending_unique
    ON library_invitations (library_id, user_id)
    WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_library_invite_library
    ON library_invitations (library_id, status, created_at);
CREATE INDEX IF NOT EXISTS idx_library_invite_user
    ON library_invitations (user_id, status);

ALTER TABLE libraries ADD COLUMN cover_blob_owner_id TEXT;
