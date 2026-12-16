-- 0047_wave3_ops_security: Khetm production-ready Wave 3
-- (§2.21 performance, §2.22 security/privacy).
--
-- * users.deleted_at: account-deletion marker. Deletion anonymizes
--   the account row (email/name/profile scrubbed, credentials
--   revoked) instead of cascading into other users' libraries and
--   discussions; see docs/privacy.md.
-- * idempotency_keys: replay protection for operations where a
--   duplicate would cause harm (post creation first). One row per
--   (user, endpoint, key); the stored response is replayed verbatim.
-- * Cursor-pagination indexes for the Wave 3 paginated lists
--   (library content/sections/responsibilities, join requests,
--   invitations, blocks) so keyset pages never table-scan.
ALTER TABLE users ADD COLUMN deleted_at INTEGER;

CREATE TABLE IF NOT EXISTS idempotency_keys (
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    endpoint TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    response_json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, endpoint, idempotency_key)
);
CREATE INDEX IF NOT EXISTS idx_idempotency_keys_created
    ON idempotency_keys (created_at);

CREATE INDEX IF NOT EXISTS idx_library_ref_library_recent
    ON library_content_references (library_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_library_sections_order
    ON library_sections (library_id, position ASC, created_at ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_library_resp_library_recent
    ON library_responsibilities (library_id, created_at ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_library_join_req_library_status
    ON library_join_requests (library_id, status, created_at ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_library_join_req_user_recent
    ON library_join_requests (user_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_library_invite_library_status
    ON library_invitations (library_id, status, created_at ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_library_invite_user_recent
    ON library_invitations (user_id, status, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_user_blocks_blocker_recent
    ON user_blocks (blocker_id, created_at DESC, blocked_id DESC);
