# Feed & Discovery (Stage 3)

Master plan §8 (walls/feeds), §9 (search & discovery). This document
is the design contract; `crates/core/src/services/feed.rs` is the
implementation.

## Activity model

One `social_activities` row per social action (migration 0039),
written **in the same transaction** as the mutation it describes.
Walls are query-time presentations over this single table — an
activity is never duplicated because it appears in several walls
(§8.7), and feed generation is query-based with cursor pagination,
never a materialized per-user feed or event stream (§8.6).

Social activities are separate from the audit log
(`activity_events`, append-only, written only by `audit::record`):
audit events (failed uploads, password changes, permission
evaluations, internal failures) never become social activities, and
social activities carry no audit payload (no IPs, user agents, or
metadata diffs). `details` holds small display facts only — never
file names or content — so a stale row cannot leak metadata after
access is revoked.

Recorded types and their producers:

| Type | Producer | Category tab |
|---|---|---|
| `post_created` | `posts::create_post` | Posts |
| `library_created` | `libraries::create_library` | Libraries |
| `library_joined` | `libraries::join_library` (actual insert only) | Libraries |
| `library_content_added` | `libraries::add_content` | Files |
| `file_shared` | `permissions::set_sharing_mode` (→ selected/public), `grants::create_grant` (new grants only) | Files |
| `follow_created` | `social::follow` (actual insert only) | All only |
| `live_started`, `debate_started`, `contribution_created` | Stage 4 | Live / Debates / Contributions |

Migration 0039 backfills activities for existing posts, libraries,
memberships, content references, follows, and currently-public
nodes (deterministic `bf-…` ids, `INSERT OR IGNORE`), so discovery
works on existing data with zero follows. A public node's
`file_shared` backfill is timestamped at its `updated_at` — the
exact publication moment is not recorded anywhere.

## Visibility (never stored, always re-evaluated)

Feed reads re-evaluate the target's **current** visibility, so
making content private, revoking a grant, blocking a node, or
leaving a library hides past activities from newly-unauthorized
viewers on the next read. Rules per activity:

- The actor always sees their own activities (except ones whose
  target is trashed/blocked/deleted — those vanish for everyone).
- `post_created`: the post's own visibility (standalone = any
  authenticated caller; associated = follows the content/library;
  author/admin always). Deleted posts vanish.
- `library_created` / `library_joined`: the library must be visible
  to the caller (public, or member/owner/admin). Members-only
  libraries never appear in Discover or search for non-members.
- `library_content_added`: library visible **and** node readable
  through the permission engine. A Selected file in a public
  library is invisible to non-members, metadata included (§8.6).
- `file_shared`: node readable through the permission engine.
- `follow_created`: target visible (user = always; library =
  library visibility; file = engine Read). Follows appear on
  personal/following walls under All, never in Discover.

Node readability on feed/search paths uses
`permissions::readable_nodes`, a batched evaluation with the same
`evaluate` decision as single `can` checks but a bounded number of
queries (node rows, ancestor expansion by level, grants, rules,
library references).

## Walls

- **Discover** (`GET /api/v1/feed/discover`): public-facing stream —
  standalone posts, public-library activity, public/readable shared
  content. Excludes follows. Works with zero follows (§9.1).
- **Following** (`GET /api/v1/feed/following`): activities whose
  actor is a followed user, whose library context is a followed
  library, or whose node is a followed file. Own activities are
  excluded (you cannot follow yourself).
- **Personal** (`GET /api/v1/users/{id}/wall`): the user's own
  activities plus follows targeting them, filtered by the caller's
  visibility (the owner sees everything of theirs that still
  exists).
- **Library** (`GET /api/v1/libraries/{id}/wall`): activities in the
  library's context (created/joined/content added/posts associated
  with the library). Invisible library → 404. Items are still
  visibility-filtered per caller.

All walls accept `category` (all/posts/files/live/debates/
libraries/contributions), `limit` (bounded), and an opaque
`cursor`. Pagination is keyset on `(created_at, id)` descending;
the cursor encodes the last scanned row, so pages are stable under
concurrent inserts and visibility filtering never repeats or skips
visible rows.

## Unified search & discovery

`GET /api/v1/search/unified?q=&type=&cursor=&limit=` searches files
(existing FTS5 index + name substring), folders, libraries, people,
and posts in one call (`type`: all/files/folders/libraries/people/
posts; debates/live/contributions are accepted and return empty
until Stage 4). Results respect authorization exactly like feeds:
public content is discoverable, Selected only with Read, private
never, members-only libraries hidden from non-members. Ranking is a
documented heuristic (name/title prefix match > substring match >
content match, recency tiebreak); pagination is an opaque offset
cursor because multi-arm merges cannot keyset-paginate (same
approach as the inherited file search).

`GET /api/v1/discovery` returns honest, simple heuristics for a
new user (§9.1) — no fake data, no forced onboarding:

- **Recommended libraries**: public libraries by member count,
  then recency (caller's memberships/follows flagged, not hidden).
- **Trending files**: public files by social-activity count in the
  last 30 days, then recency; falls back to recent public files.
- **Suggested people**: users by follower count, excluding the
  caller and people they already follow.

## Decisions / flags

- Follow activities are excluded from Discover (noise + leak
  surface); they remain on personal/following walls.
- Going Private records no activity; live visibility evaluation
  hides earlier ones. Unsharing/removing content likewise records
  nothing (the audit log keeps the record).
- Library wall includes membership activities; a public library's
  member joins are visible to anyone who can see the library
  (membership lists are already visible the same way).
- Search ranking and discovery heuristics are deliberately simple
  and documented above; no personalization yet.
