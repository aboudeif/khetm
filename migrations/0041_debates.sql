-- 0041_debates: Khetm Stage 4 debates around content
-- (master plan §7.4; design contract in
-- docs/architecture/debates.md).
--
-- A debate is an independent social activity associated with one
-- file, folder, or library. It may have structured sides
-- (positions) that participants join, and arguments (one reply
-- level, mirroring post comments). Debaters may reference selected
-- pages/portions in argument text; as with live sessions, a debate
-- never grants access to the source file.
--
-- Initiation/visibility follows the live-session default for
-- unresolved decision #3: anyone who can read/see the associated
-- content (including publicly readable files they do not own, the
-- plan's agreed direction) may start a debate; visibility follows
-- the content, enforced in the service.
--
-- Also rebuilds `reactions` to accept debate targets (SQLite
-- cannot alter a CHECK in place; the copy preserves every row).
--
-- Reversible: drop the four debate tables; reactions rebuild is
-- data-preserving.
CREATE TABLE IF NOT EXISTS debates (
    id TEXT PRIMARY KEY,
    creator_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    node_kind TEXT NOT NULL CHECK (node_kind IN ('file', 'folder', 'library')),
    node_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'closed')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_debates_status
    ON debates (status, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_debates_node
    ON debates (node_kind, node_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_debates_creator
    ON debates (creator_id, created_at DESC);

-- Structured positions. A debate may have no sides (open
-- discussion); when sides exist, participants may join one.
CREATE TABLE IF NOT EXISTS debate_sides (
    id TEXT PRIMARY KEY,
    debate_id TEXT NOT NULL REFERENCES debates (id) ON DELETE CASCADE,
    label TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_debate_sides_debate
    ON debate_sides (debate_id, position ASC);

CREATE TABLE IF NOT EXISTS debate_participants (
    debate_id TEXT NOT NULL REFERENCES debates (id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    side_id TEXT REFERENCES debate_sides (id) ON DELETE SET NULL,
    joined_at INTEGER NOT NULL,
    PRIMARY KEY (debate_id, user_id)
);

CREATE TABLE IF NOT EXISTS debate_arguments (
    id TEXT PRIMARY KEY,
    debate_id TEXT NOT NULL REFERENCES debates (id) ON DELETE CASCADE,
    side_id TEXT REFERENCES debate_sides (id) ON DELETE SET NULL,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    parent_argument_id TEXT REFERENCES debate_arguments (id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_debate_arguments_debate
    ON debate_arguments (debate_id, created_at ASC, id ASC);
CREATE INDEX IF NOT EXISTS idx_debate_arguments_parent
    ON debate_arguments (parent_argument_id);

-- Reactions: accept debate and debate-argument targets.
CREATE TABLE reactions_new (
    target_kind TEXT NOT NULL CHECK (target_kind IN
        ('post', 'post_comment', 'debate', 'debate_argument')),
    target_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('like', 'love', 'insightful')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (target_kind, target_id, user_id)
);
INSERT INTO reactions_new (target_kind, target_id, user_id, kind, created_at)
    SELECT target_kind, target_id, user_id, kind, created_at FROM reactions;
DROP TABLE reactions;
ALTER TABLE reactions_new RENAME TO reactions;
CREATE INDEX IF NOT EXISTS idx_reactions_target
    ON reactions (target_kind, target_id);
