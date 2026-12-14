-- 0036_libraries: Khetm Stage 2 libraries & governance (master plan
-- §4.3, §4.4, §6; design contract in docs/architecture/libraries.md).
--
-- A library organizes and references user-owned content; it never
-- owns files. Sections are one level only (no nested libraries, no
-- nested sections) and own nothing. Membership is a dynamic access
-- group evaluated live by the permission engine — removing a member
-- or a reference revokes the derived access on the next check.
--
-- Unresolved decision #1 (visibility / membership policy): the
-- schema carries both settings with defaults visibility='public',
-- membership_policy='open'. Only the open policy is enforced today;
-- 'approval' / 'invitation' values are accepted in settings but
-- joining under them is rejected until the policy is decided, so no
-- silent behavior is invented.
--
-- Reversible: dropping these five tables removes the feature; no
-- existing table is altered and no user data is touched.
CREATE TABLE IF NOT EXISTS libraries (
    id TEXT PRIMARY KEY,
    owner_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    -- Cover image bytes live in the blob store (like avatars, 0033);
    -- this column holds only the BLAKE3 hash naming them.
    cover_blob_hash TEXT,
    visibility TEXT NOT NULL DEFAULT 'public'
        CHECK (visibility IN ('public', 'members')),
    membership_policy TEXT NOT NULL DEFAULT 'open'
        CHECK (membership_policy IN ('open', 'approval', 'invitation')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_libraries_owner ON libraries (owner_id);
CREATE INDEX IF NOT EXISTS idx_libraries_visibility
    ON libraries (visibility, created_at);

-- One level of sections per library. A section is an organizational
-- unit only: it has no owner and owns no files.
CREATE TABLE IF NOT EXISTS library_sections (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    position INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (library_id, name)
);

CREATE INDEX IF NOT EXISTS idx_library_sections_library
    ON library_sections (library_id, position, created_at);

-- Membership rows. The owner is inserted as a member at creation so
-- membership checks stay uniform; the owner can neither leave nor be
-- removed (enforced in the service).
CREATE TABLE IF NOT EXISTS library_members (
    library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    joined_at INTEGER NOT NULL,
    PRIMARY KEY (library_id, user_id)
);

CREATE INDEX IF NOT EXISTS idx_library_members_user
    ON library_members (user_id);

-- Responsible assignments, scoped by section: section_id NULL means
-- the whole library. Multiple responsibles per section are allowed
-- (unresolved decision #7; current default: yes). Partial unique
-- indexes because SQLite treats NULLs as distinct in UNIQUE.
CREATE TABLE IF NOT EXISTS library_responsibilities (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    section_id TEXT REFERENCES library_sections (id) ON DELETE CASCADE,
    created_by TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_library_resp_whole_unique
    ON library_responsibilities (library_id, user_id)
    WHERE section_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_library_resp_section_unique
    ON library_responsibilities (library_id, user_id, section_id)
    WHERE section_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_library_resp_library
    ON library_responsibilities (library_id);
CREATE INDEX IF NOT EXISTS idx_library_resp_user
    ON library_responsibilities (user_id);

-- Content references: a library points at a user-owned file/folder
-- without copying or owning it. The same node may be referenced by
-- many libraries, and by multiple sections of one library
-- (unresolved decision #11; current default: allowed). One
-- reference per (library, section, node); section_id NULL means the
-- library's unsectioned area. Deleting a section unsections its
-- references instead of deleting them.
CREATE TABLE IF NOT EXISTS library_content_references (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES libraries (id) ON DELETE CASCADE,
    section_id TEXT REFERENCES library_sections (id) ON DELETE SET NULL,
    node_kind TEXT NOT NULL CHECK (node_kind IN ('file', 'folder')),
    node_id TEXT NOT NULL,
    added_by TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_library_ref_unsectioned_unique
    ON library_content_references (library_id, node_kind, node_id)
    WHERE section_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS idx_library_ref_sectioned_unique
    ON library_content_references (library_id, section_id, node_kind, node_id)
    WHERE section_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_library_ref_library
    ON library_content_references (library_id, section_id, created_at);
CREATE INDEX IF NOT EXISTS idx_library_ref_node
    ON library_content_references (node_kind, node_id);
