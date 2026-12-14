-- 0040_live_sessions: Khetm Stage 4 live sessions around content
-- (master plan §7.3; design contract in docs/architecture/live.md).
--
-- A live session is a social activity associated with one file,
-- folder, or library. The presenter may show specific pages or a
-- portion of a document (`presented_from`/`presented_to` are
-- presentation metadata only): starting or attending a session
-- NEVER grants permission to read or download the source file —
-- the full file experience stays governed by the sharing
-- permissions (plan §7.3, Stage 4 acceptance).
--
-- Transport is unresolved decision #9: no media stack is built.
-- `transport_kind`/`join_url` are the documented seam — 'none'
-- (session domain only) or 'external' (provider-agnostic join URL,
-- e.g. a third-party meeting link) — so WebRTC/HLS can plug in
-- later without schema change. Recording policy is likewise not
-- decided; nothing is recorded.
--
-- Initiation/visibility on Selected files is unresolved decision
-- #3; documented default: anyone who can read/see the associated
-- content may start a session around it, and session visibility
-- follows the content (enforced in the service, not the schema).
--
-- Reversible: drop the three tables.
CREATE TABLE IF NOT EXISTS live_sessions (
    id TEXT PRIMARY KEY,
    host_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    node_kind TEXT NOT NULL CHECK (node_kind IN ('file', 'folder', 'library')),
    node_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'scheduled'
        CHECK (status IN ('scheduled', 'live', 'ended', 'cancelled')),
    scheduled_at INTEGER,
    started_at INTEGER,
    ended_at INTEGER,
    transport_kind TEXT NOT NULL DEFAULT 'none'
        CHECK (transport_kind IN ('none', 'external')),
    join_url TEXT,
    presented_from INTEGER CHECK (presented_from IS NULL OR presented_from >= 0),
    presented_to INTEGER CHECK (presented_to IS NULL OR presented_to >= 0),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    CHECK (presented_from IS NULL OR presented_to IS NULL
        OR presented_from <= presented_to)
);

CREATE INDEX IF NOT EXISTS idx_live_sessions_status
    ON live_sessions (status, started_at DESC);
CREATE INDEX IF NOT EXISTS idx_live_sessions_node
    ON live_sessions (node_kind, node_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_live_sessions_host
    ON live_sessions (host_id, created_at DESC);

-- Attendance. The host is inserted as a participant at creation.
-- Leaving sets `left_at`; rejoining clears it. Viewer counts are
-- participants with `left_at IS NULL` on a live session.
CREATE TABLE IF NOT EXISTS live_participants (
    session_id TEXT NOT NULL REFERENCES live_sessions (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role TEXT NOT NULL DEFAULT 'viewer' CHECK (role IN ('host', 'viewer')),
    joined_at INTEGER NOT NULL,
    left_at INTEGER,
    PRIMARY KEY (session_id, user_id)
);

CREATE INDEX IF NOT EXISTS idx_live_participants_user
    ON live_participants (user_id, joined_at DESC);

-- Session discussion (chat). Posting requires a live session and
-- current participation; reading follows session visibility.
CREATE TABLE IF NOT EXISTS live_messages (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES live_sessions (id) ON DELETE CASCADE,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    deleted_at INTEGER,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_live_messages_session
    ON live_messages (session_id, created_at ASC, id ASC);
