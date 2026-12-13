-- 0035_sharing_modes_permissions: Khetm Stage 1 sharing model.
-- Every file/folder gains a sharing mode (private | selected |
-- public) and a blocked flag; `permission_rules` holds per-capability
-- allow/deny rules for user / library / public subjects.
--
-- Backfill preserves existing access exactly: nodes that already
-- have a recipient grant or a live (non-revoked) share link become
-- 'selected'; everything else stays 'private'. No data is deleted,
-- so the migration is reversible by dropping the new columns/table
-- (SQLite >= 3.35 DROP COLUMN) if ever needed.
ALTER TABLE files ADD COLUMN sharing_mode TEXT NOT NULL DEFAULT 'private'
    CHECK (sharing_mode IN ('private', 'selected', 'public'));
ALTER TABLE files ADD COLUMN is_blocked INTEGER NOT NULL DEFAULT 0
    CHECK (is_blocked IN (0, 1));
ALTER TABLE folders ADD COLUMN sharing_mode TEXT NOT NULL DEFAULT 'private'
    CHECK (sharing_mode IN ('private', 'selected', 'public'));
ALTER TABLE folders ADD COLUMN is_blocked INTEGER NOT NULL DEFAULT 0
    CHECK (is_blocked IN (0, 1));

UPDATE files SET sharing_mode = 'selected'
WHERE id IN (SELECT node_id FROM grants WHERE node_kind = 'file')
   OR id IN (SELECT file_id FROM shares
             WHERE file_id IS NOT NULL AND revoked_at IS NULL);
UPDATE folders SET sharing_mode = 'selected'
WHERE id IN (SELECT node_id FROM grants WHERE node_kind = 'folder')
   OR id IN (SELECT folder_id FROM shares
             WHERE folder_id IS NOT NULL AND revoked_at IS NULL);

-- One rule per (node, subject, capability). `subject_id` is the user
-- id for subject_kind='user', the library id for 'library' (Stage 2),
-- and '' for 'public'. Absence of a row is "No Rule", not Deny.
CREATE TABLE IF NOT EXISTS permission_rules (
    id TEXT PRIMARY KEY,
    node_kind TEXT NOT NULL CHECK (node_kind IN ('file', 'folder')),
    node_id TEXT NOT NULL,
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('user', 'library', 'public')),
    subject_id TEXT NOT NULL DEFAULT '',
    capability TEXT NOT NULL CHECK (capability IN
        ('read', 'download', 'comment', 'broadcast', 'debate', 'share', 'print')),
    effect TEXT NOT NULL CHECK (effect IN ('allow', 'deny')),
    created_by TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    UNIQUE (node_kind, node_id, subject_kind, subject_id, capability)
);

CREATE INDEX IF NOT EXISTS idx_permission_rules_node
    ON permission_rules (node_kind, node_id);
CREATE INDEX IF NOT EXISTS idx_permission_rules_subject
    ON permission_rules (subject_kind, subject_id);
CREATE INDEX IF NOT EXISTS idx_files_sharing_mode
    ON files (sharing_mode, is_deleted);
CREATE INDEX IF NOT EXISTS idx_folders_sharing_mode
    ON folders (sharing_mode);
