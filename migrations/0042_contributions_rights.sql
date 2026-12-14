-- 0042_contributions_rights: Khetm Stage 4 contributions with
-- provenance + distribution-rights declarations (master plan
-- §7.5, §10; design contract in
-- docs/architecture/contributions.md).
--
-- A contribution is a useful addition related to content —
-- additional source, correction, translation, supporting
-- document, updated version, research note — associated with one
-- file, folder, or library. It retains its author and provenance
-- (original author / source note) and is never confused with
-- ownership of the original file: contributing changes no
-- ownership, sharing mode, or permission. An attached file is a
-- reference to the contributor's own (or public) file, never a
-- copy; `version_id` optionally links an updated-version
-- contribution to the exact file version it describes.
--
-- Rights declarations distinguish file owner, original author,
-- uploader, and authorized distributor (plan §10): one current
-- declaration per node, recorded by the owner (or admin), stating
-- the basis on which the content is distributed plus an optional
-- license note and original-author attribution. Declarations are
-- attribution data, not a legal determination; dispute procedure
-- is unresolved decision #10 and lives with moderation.
--
-- Reversible: drop the two tables.
CREATE TABLE IF NOT EXISTS contributions (
    id TEXT PRIMARY KEY,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN (
        'source', 'correction', 'translation', 'supporting_document',
        'updated_version', 'research_note', 'other')),
    title TEXT NOT NULL,
    body TEXT NOT NULL DEFAULT '',
    node_kind TEXT NOT NULL CHECK (node_kind IN ('file', 'folder', 'library')),
    node_id TEXT NOT NULL,
    attachment_file_id TEXT,
    version_id TEXT,
    original_author TEXT NOT NULL DEFAULT '',
    source_note TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'published'
        CHECK (status IN ('published', 'removed')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_contributions_node
    ON contributions (node_kind, node_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_contributions_author
    ON contributions (author_id, created_at DESC);

-- One current distribution-rights declaration per node.
CREATE TABLE IF NOT EXISTS rights_declarations (
    node_kind TEXT NOT NULL CHECK (node_kind IN ('file', 'folder')),
    node_id TEXT NOT NULL,
    declared_by TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    basis TEXT NOT NULL CHECK (basis IN (
        'owner', 'author', 'authorized_distributor', 'unknown')),
    original_author TEXT NOT NULL DEFAULT '',
    license_note TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (node_kind, node_id)
);
