# Khetm — Profiles, Follows, Posts (Stage 2)

Status: implemented in Stage 2 (migrations 0037/0038,
`services/social.rs`, `services/posts.rs`). Master plan §4.1,
§4.5, §7.1, §7.2.

## Profiles
Public profile = display name, bio, website, avatar, follower/
following/library counts. Email and role are never exposed.
`PATCH /api/v1/me/profile` updates own fields with validation
(website must be http(s) or empty).

## Follows
Users follow users, libraries and files. Always open, no approval,
unfollow any time, idempotent. Following never grants access: the
permission engine never consults the follow graph. Following a
file requires already being able to read it and following a
library requires seeing it, so the graph is not an existence
oracle for restricted content.

## Posts, comments, reactions
- A post is one entity: standalone, or associated with a file,
  folder or library, with optional file attachments (references;
  owned by the author or Public). Never duplicated per feed.
- Comments belong to posts, one reply level. They live in
  `post_comments`; the inherited file-bound `comments` table is
  untouched.
- Reactions: one per user per target (post or comment), kinds
  `like` / `love` / `insightful`; setting replaces, counts returned.
- Visibility (unresolved #8, documented default): standalone posts
  are visible to authenticated callers; associated posts follow
  their content — Read on the node, or library visibility. Author
  and admins always see theirs. Invisible posts answer 404 on
  every endpoint, and attachments the caller cannot read are
  omitted from views.
- Edit/delete: author or admin; deletes are soft.
- UI (gap closure): post composer on Home (standalone, optional
  attachment from recent files) and on library walls (associated
  posts); personal wall on profiles, library wall on library
  pages; followers (`/users/:id/followers`) and following
  (`/me/following`) pages. `/` lands on the Home feed for
  authenticated users; the file browser stays at `/files`
  ("My Files" nav) — one route line to revert.
- A block in either direction hides the profile (404), like
  suspension; admins and the user themself are excepted.
