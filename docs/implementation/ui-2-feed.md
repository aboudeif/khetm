# Khetm — Phase UI-2: Feed and Social Interactions

Implementation record for Phase UI-2 of the Frontend & UI
Remediation Plan (§3.1–3.3, §5.1–5.3, §6–§8, §9 UI-2, §10 Feed,
§11). Frontend-only; no backend change was needed — every
interaction uses an endpoint that already existed. (A second
commit re-triggered CI after the first run's release-build jobs
hung on degraded runners; the token cannot cancel runs.)

## What was built

- **FeedCard** (`pages/feed.rs`): actor header with initials
  avatar, name link, activity description (actor name no longer
  duplicated in the line; library name left to the library
  block), localized relative timestamp (`format_relative_ms`,
  `time.*` keys in all 9 locales, short-date fallback at a
  week). Content is the primary object below the header.
- **Post cards**: body, attachment previews from the existing
  `{file_id, name, sharing_mode}` DTO (extension badge/icon,
  localized sharing mode, safe navigation to the existing file
  views; no invented size/thumbnail), reaction control with
  count (like/love/insightful, toggle/replace/remove,
  `aria-pressed`), comment toggle with live count, and a
  more-actions menu (open post, report).
- **API wrappers** (`api.rs`): `get_post`, `list_post_comments`,
  `create_post_comment`, `update_post_comment`,
  `delete_post_comment`, `set_reaction`, `remove_reaction`, and
  `report_target` now takes the real category + details. Typed
  DTOs (`PostDetailItem`, `PostCommentItem`,
  `ReactionCountItem`, `ReactionStateItem`); existing
  `fetch_json`/`fetch_empty` conventions; errors are localized
  via `ApiError`, never raw server text. Summary DTOs now keep
  the `node_kind`/`node_id`/timestamp fields the backend already
  returned. Post comments stay separate from file comments.
- **Post details/comments**: dedicated `PostComments` component
  (`components/social.rs`) — list, create, one-level replies,
  edit/delete for author or admin (the server rule), per-comment
  reactions, loading/error/empty states, refetch after every
  mutation, count callback to the owning card.
  **Decision:** comments expand inline on the card for quick
  discussion, and `/posts/:id` is the canonical linkable post
  page rendering the same component. Both are real; neither is
  a placeholder.
- **Report form**: category select (copyright/abuse/spam/
  privacy/other, the backend catalog) + optional details, with
  pending/error/success states, replacing the hardcoded-`other`
  one-click report on feed cards and the library page.
- **Composer**: reusable for standalone, file-, folder-, and
  library-associated posts (context label shown). Searchable
  attachment picker replaces the first-50 select: it scans the
  caller's own files across all folders through cursor pages
  (100/page, up to 10 pages, 20 results shown, truncation
  notice when the scan bound is hit), previews selected files
  (type badge, name, size) before publishing, allows up to the
  server's 10 attachments, and is single-flight with
  publishing/success/error feedback. Server ownership/sharing
  rules are never bypassed.
- **Other cards** (§5.2, returned data only): file/folder
  preview with localized sharing mode and `format_size` (the
  raw `"{size} KB"` string is gone); library identity with
  visibility + member count; live card with localized status,
  host link, viewer count, external join link labelled external,
  and a link to `/live`; debate card with status, creator,
  participants/arguments, link to `/debates`; contribution card
  with localized kind, contributor, original author, link to
  `/contributions`. `LibrarySummary` is thin (no cover/
  description/follower count) — the card shows only what it
  carries; see gaps below.
- **Interaction quality (§7)**: pending/disabled/localized-error
  handling and UI refresh on feed load-more, discovery rail
  follow toggles (follow/unfollow with confirmed state),
  discovery load failure (error + retry, previously silent),
  trending-file links, and the libraries surfaces (join/leave/
  request/respond/follow/create, invitations/sections/content/
  contributions/members load failures, profile follow/block).
  No silent `let _ =` / `is_ok()` handlers remain on these
  surfaces.
- **Localization**: 60 new keys in all 9 locale files with
  matching placeholders; the existing feed/post/trust/social
  keys were also backfilled into the 7 lagging locales so
  touched surfaces never render raw keys. The library content
  table's raw `sharing_mode` string is localized. RTL/LTR via
  logical CSS properties; tokens only in new CSS.
- **Tests**: Playwright `tests/e2e/feed.spec.ts` covers
  Discover/Following switching, category filters, cursor
  pagination, post creation with attachment selection, reaction
  add/switch/remove, post comments (create/edit/reply/delete +
  post page), and report submission verified against
  `GET /reports/mine`. Unit tests cover the relative-time
  bands, initials, file icon/badge, and sharing labels.

## Backend contract gaps (documented, not worked around)

1. **No `avatar_url` on social summaries** (audit gap 1):
   actors render an initials avatar. Guessing
   `/api/v1/users/{id}/avatar` would probe for possibly-absent
   images; adding `avatar_url` to the summary DTOs is the clean
   fix, for a later backend decision.
2. **Thin attachment DTO** (audit gap 2): no category/mime,
   size, or thumbnail, so previews use the name's extension and
   the sharing mode only.
3. **Thin `LibrarySummary`** (audit gap 3): no cover,
   description, or follower count for library cards/rail.
4. **No comments pagination** (audit gap 5):
   `GET /posts/{id}/comments` takes only `limit`; the client
   requests 200 and long threads truncate at that bound.
5. **No attachable-files endpoint**: nothing enumerates
   own + public files a user may attach, so the picker searches
   the caller's own files (paginated scan, documented bound).
   Public files of other users remain attachable through the
   API but are not listed in the picker.
6. **Library list DTO has no `is_following`**: the libraries
   page tracks follow state locally after a confirmed action;
   the initial state cannot be shown until the DTO carries it.

## Limitations

- Live/debate cards link to the `/live` and `/debates` listings;
  detail pages are Phase UI-5.
- Unified-search result navigation beyond library/user remains
  Phase UI-5 (post hits will link to `/posts/:id` then).
- File-associated composer use (posting about a file from its
  preview) is Phase UI-4; the composer already accepts the
  association.
