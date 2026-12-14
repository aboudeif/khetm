-- 0038_posts: Khetm Stage 2 posts, post comments, reactions
-- (master plan §7.1, §7.2).
--
-- A post is an independent entity: standalone, or associated with
-- one file/folder/library. It is never duplicated per feed (Stage 3
-- distributes the same row). Post comments live in their own table:
-- the inherited `comments` table is file-bound (file_id NOT NULL,
-- anchors, read markers) and stays untouched.
--
-- Post visibility (unresolved decision #8) is enforced in the
-- service, not the schema: standalone posts are public to
-- authenticated callers; associated posts follow the visibility of
-- their content.
--
-- Reversible: drop the four tables.
CREATE TABLE IF NOT EXISTS posts (
    id TEXT PRIMARY KEY,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    node_kind TEXT CHECK (node_kind IN ('file', 'folder', 'library')),
    node_id TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    deleted_at INTEGER,
    CHECK ((node_kind IS NULL AND node_id IS NULL)
        OR (node_kind IS NOT NULL AND node_id IS NOT NULL))
);

CREATE INDEX IF NOT EXISTS idx_posts_author
    ON posts (author_id, created_at);
CREATE INDEX IF NOT EXISTS idx_posts_node
    ON posts (node_kind, node_id, created_at);
CREATE INDEX IF NOT EXISTS idx_posts_recent
    ON posts (created_at) WHERE deleted_at IS NULL;

-- File attachments on a post (references, never copies). Listing
-- filters out attachments the caller cannot read.
CREATE TABLE IF NOT EXISTS post_attachments (
    post_id TEXT NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
    file_id TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (post_id, file_id)
);

CREATE TABLE IF NOT EXISTS post_comments (
    id TEXT PRIMARY KEY,
    post_id TEXT NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
    parent_comment_id TEXT REFERENCES post_comments (id) ON DELETE CASCADE,
    author_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    body TEXT NOT NULL,
    edited_at INTEGER,
    deleted_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_post_comments_post
    ON post_comments (post_id, created_at);
CREATE INDEX IF NOT EXISTS idx_post_comments_parent
    ON post_comments (parent_comment_id);

-- One reaction per user per target; setting a new kind replaces
-- the old. Kind catalog is determined during implementation
-- (plan §7.2): like / love / insightful.
CREATE TABLE IF NOT EXISTS reactions (
    target_kind TEXT NOT NULL CHECK (target_kind IN ('post', 'post_comment')),
    target_id TEXT NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('like', 'love', 'insightful')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (target_kind, target_id, user_id)
);

CREATE INDEX IF NOT EXISTS idx_reactions_target
    ON reactions (target_kind, target_id);
