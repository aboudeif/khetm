# Khetm — Frontend UI Audit (Phase UI-0)

Audit date: 2026-12-14. Baseline: `main` at `7cd4d04`
(`7cd4d04f42b729d3f6865b87b1a02772263cde6f`), verified against the
remote before this audit. Baseline CI on that commit: success
(GitHub Actions run 49237626328, all jobs including frontend trunk
build and Playwright e2e). This document verifies §3 of the Frontend
& UI Remediation Plan against that baseline, maps backend endpoints
to frontend wrappers, lists the registered frontend routes and
reusable components, and records backend contract gaps exactly.
No backend change is proposed or made in this phase.

Method: read `docs/architecture/*.md`,
`docs/implementation/feature-status.md`, the server route modules
(`crates/server/src/routes/{posts,social,libraries,feed,discovery,live,debates,contributions,trust}.rs`),
the core DTOs they serialize, `crates/frontend/src/api.rs`,
`crates/frontend/src/main.rs` (router),
`crates/frontend/src/components/nav.rs`,
`crates/frontend/src/pages/{feed,libraries}.rs`,
`crates/frontend/src/styles.css`, the locale files, and
`tests/e2e/`.

## 1. Verdict on the §3 findings

Every §3 finding is **confirmed** on the baseline, with the
refinements noted per item. Nothing in §3 was refuted.

### 3.1 Feed (`crates/frontend/src/pages/feed.rs`) — confirmed

Existing: Discover/Following toggle, 7 category tabs
(all/posts/files/live/debates/libraries/contributions), cursor
pagination (`fetch_feed`, limit 20), discovery rail (recommended
libraries, live now, active debates, trending files, suggested
people), post composer, `WallList` for personal/library walls,
report button. Loading, error and empty states exist on Home and
walls.

Gaps, all confirmed in `FeedCard` (feed.rs:92):

1. Reaction/comment counts render as one `feed.post_meta` text line;
   there is no reaction control and no comment control, even though
   `PostSummaryItem.my_reaction` is already deserialized.
2. Attachments render as a file icon + filename only
   (`.feed-attachment`); node cards add a raw `"{size} KB"` string
   (hardcoded unit, not localized, not `format_size`). No preview,
   type badge, or navigation to the file.
3. No actor avatar and no timestamp anywhere on the card, although
   `FeedItem.created_at` and `PostSummaryItem.created_at` are
   deserialized. `format.rs` already has `format_short_date_ms` /
   `format_datetime_ms` (English month names; no relative-time or
   localized formatter exists).
4. No post details/comments experience; no `/posts/:id` route.
5. Live cards show badge/title/description/viewer count and, when
   present, an external `join_url` link — but no internal session
   page. Debate cards are summary-only. Neither links anywhere
   internal.
6. Contribution cards are informational (chip, title, author,
   original author).
7. Report uses `report_target`, which hardcodes
   `category: "other"` and empty details (api.rs, with a comment
   admitting the full form is future UI). Failure is silent
   (`if … is_ok()`), and there is no pending state.
8. Visual hierarchy: actor line first, content second; the content
   is not yet the primary object. Also the actor name is duplicated
   (link text plus the activity line that already embeds `{actor}`).

Additional confirmed issues not in §3: rail follow buttons ignore
errors and never refresh (`let _ = follow_target(…).await`, feed.rs
rail callbacks); the discovery fetch failure is silent
(`if let Ok(found)`); trending-file rows are not links.

### 3.2 Post composer — confirmed

`PostComposer` (feed.rs:785) loads `list_files_all` sorted by
`updated_at desc`, filters out folders, takes 50, offers a single
`<select>` attachment, no search, no preview. Publishing state
exists (button disabled while publishing or body empty) and errors
surface; there is no success feedback beyond the wall reloading,
and the file list load failure is silent. The composer is reusable
for standalone and node-associated posts (library wall uses it);
it is not yet used for file-associated posts.

### 3.3 Social API integration — confirmed

Backend routes exist exactly as listed in §3.3, plus
`GET /posts` (list, filters `author_id`, `node_kind`+`node_id`) and
`PATCH/DELETE /posts/{id}`. The frontend client has only
`create_post`. There are **no wrappers** for post get/list/update/
delete, post comments (list/create/update/delete), or reactions
(set/remove). File comments (`list_comments`, `post_comment`, … on
`/files/{id}/comments`) are a separate resource and must stay
separate from post comments.

### 3.4 Libraries (`crates/frontend/src/pages/libraries.rs`) — confirmed

Existing: listing + create, invitations (mine, accept/decline,
invite by email lookup), join/leave/join-request + approve/reject,
details, sections list, content table, members, ownership
transfer, cover upload, contributions list, library wall +
composer for members.

Gaps confirmed:

1. Listing is a basic card grid (cover, name, description,
   member/content counts, join/request/follow buttons). No search,
   filter, or discovery treatment; `list_libraries` hardcodes
   `limit=100` with no pagination.
2. Sections render as non-interactive pill labels with counts; no
   section navigation or filtering of content by section, although
   `LibraryContentItem.section_id` is available.
3. Content is a two-column table (name, raw `sharing_mode` string —
   unlocalized enum text). Rows are not links; no preview, owner,
   size, type, or navigation.
4. Hierarchy on the details page is flat: cover, header, report
   button, sections, content, wall, manage, contributions.
5. Management (members, join requests, invite, transfer, cover) is
   rendered inline below the wall via `LibraryManage`, mixed with
   public content; visibility is gated only by
   `is_owner || is_responsible_whole` for manager controls.
6. Section-level responsibility has **no UI at all**: no wrapper
   for `GET/POST /libraries/{id}/responsibilities` or
   `DELETE …/responsibilities/{id}`, and no section create/rename/
   delete UI (`POST/PATCH/DELETE …/sections[/{id}]` unwrapped),
   although the backend supports owner/admin/whole-library and
   section-scoped responsibles.
7. Error handling: join/leave/request/respond only reload on
   success and show nothing on failure; follow ignores the result
   entirely and does not refresh, so the button never reflects the
   new state. Sections/content/contributions load failures are
   silent (`if let Ok`). Library details has no loading state
   (blank until `library` is set) and no follow/unfollow button on
   the details page itself.

Also unwrapped: `PATCH/DELETE /libraries/{id}` (rename/settings/
delete), `DELETE /libraries/{id}/members/{user_id}` (remove
member), `POST /libraries/{id}/content` and
`DELETE …/content/{reference_id}` (add/remove content — so there
is currently no UI to add a file to a library at all),
`GET /libraries/{id}/invitations`,
`DELETE …/invitations/{id}` (revoke),
`DELETE …/join-requests/mine` (cancel),
`GET /me/library-join-requests`, `DELETE /libraries/{id}/cover`.

### 3.5 Profiles — confirmed

`ProfilePage` (libraries.rs:522) renders display name, bio,
website, follower/following/library counts, follow/unfollow
(refreshes on success, silent on failure), block, followers link,
and the personal wall. Confirmed gaps: the API returns
`avatar_url` but the page never renders it; no reusable identity
component (feed, members, followers, recommendations each render
bare name links); no loading state; empty bio renders an empty
paragraph; no report control; following list is only for self
(`/me/following`). `PATCH /me/profile` (bio/website) has no
wrapper — `update_profile` only patches display name via
`PATCH /me`, so bio/website are not editable from the UI.

### 3.6 Live sessions and debates — confirmed

Backend route sets are complete (see §3 below). The frontend has
only summary DTOs (`LiveSummaryItem`, `DebateSummaryItem`) used by
feed cards and the discovery rail. There are no Live/Debate pages,
no `/live`, `/live/:id`, `/debates`, `/debates/:id` routes, and no
wrappers for any live/debate endpoint. The frontend summary DTOs
also drop backend fields (`node_kind`, `node_id`, `scheduled_at`,
`started_at` for live; `node_kind`, `node_id`, `created_at` for
debates).

### 3.7 Contributions and rights — confirmed

The frontend displays contributions on the library page via
`fetch_contributions(node_kind, node_id)` and shows rights via
`get_rights`/`set_rights` (`RightsSection` in share dialog / file
details). Missing wrappers: create, get-by-id, update, delete
contribution. The frontend `ContributionItem` drops `node_kind`,
`node_id`, `attachment`, `version_id`, `status`, `is_author`,
`updated_at`, so provenance/attachment/authorization state cannot
be rendered even where the list is shown. No contribution
create/edit/detail UI exists.

### 3.8 Unified search — confirmed

`SearchPage` (feed.rs:646) supports query, type tabs
(all/files/folders/libraries/people/posts/live/debates/
contributions) and cursor pagination, with error and empty states
(no loading state). The backend `UnifiedType` accepts exactly
those types and `UnifiedHit.kind` is one of `file`, `folder`,
`library`, `user`, `post`, `live_session`, `debate`,
`contribution`. The renderer only links `library` and `user`;
`file`, `folder`, `post`, `live_session`, `debate`, and
`contribution` hits render as plain text. The frontend
`UnifiedHitItem` drops `score` and `created_at`, and the backend
hit carries only optional `library`/`node` summaries — there is no
post/live/debate/contribution/user summary on a hit (see contract
gaps). The header `SearchBox` is a separate inherited file search
(`/search`), not unified search.

### Shell and design system (plan §4) — confirmed

- Navigation (`components/nav.rs`) still leads with inherited
  file-management destinations: Home, Search, My Files, Images,
  Music, Videos, then Shared with me, Libraries, Documents,
  Recent, Activity, Favorites, Trash. Libraries is buried below
  the divider; there are no Live/Debates/Contributions entries;
  Settings is only in the account menu/launcher; the brand links
  to `/files`, not Home. The storage card occupies the sidebar
  footer.
- There is a mobile drawer (≤640px, hamburger + backdrop + Escape)
  and a tablet icon rail (≤900px), but **no mobile bottom
  navigation**. On the tablet rail, labels are `display:none`,
  which also removes the links' accessible names (no `aria-label`
  on nav links). The hamburger button has no `aria-expanded`.
- Tokens exist in `styles.css` `:root` (bg/surface/text/muted/
  border, gold accent `#ffb900`, accent-soft, danger/success/
  warning, focus, spacing, type scale, radius, shadows) with a
  functional dark theme. But the Stage 2–4 tail of the stylesheet
  hardcodes colors (`#f5c518` active pills, `#fdf3c4` chip,
  `#d32f2f` live badge, `#7e57c2` debate chip — violet, against
  the no-indigo/violet direction — `#f2b705` contribution chip,
  `var(--surface, #fff)` fallbacks, one-off shadows/radii), and
  file-type tiles hardcode violet (`#7c3aed`, `#6d28d9`,
  `#ede9fe`). Breakpoints (1080/900/640px) are magic numbers with
  no documented scale. `prefers-reduced-motion` and
  `:focus-visible` are already handled globally. Logical
  properties are used consistently; the drawer transform is the
  one physical-property exception, handled with an explicit
  `html[dir="rtl"]` rule.
- Localization: 9 locales (en, ar, fr, es, de, pt, tr, ru, hi),
  flat JSON files plus `redesign.json` additions merged at load.
  en and ar are synchronized (402 keys each, +296 redesign keys
  each). The other seven locales lag: 278 keys +245 redesign,
  i.e. 175 effective keys missing versus en/ar; missing keys fall
  back to the raw key or to hardcoded English strings inside
  `i18n.rs`. New keys must be added to all nine locale files to
  stay synchronized going forward.

## 2. Registered frontend routes (`crates/frontend/src/main.rs`)

Authenticated shell (`Shell` = `Nav` + outlet + uploads panel):

| Route | Page |
|---|---|
| `/`, `/home` | `HomePage` (feed) |
| `/files`, `/folders/:id` | `FilesPage`, `FolderPage` |
| `/recent`, `/shared-with-me`, `/documents`, `/favorites`, `/trash` | file views |
| `/shares` | `SharesPage` |
| `/images`, `/music`, `/videos` | media views |
| `/activity` | `ActivityPage` (audit timeline) |
| `/dashboard` | `DashboardPage` |
| `/settings` | `SettingsPage` |
| `/search` | `SearchPage` (unified search) |
| `/libraries`, `/libraries/:id` | `LibrariesPage`, `LibraryPage` |
| `/users/:id`, `/users/:id/followers`, `/me/following` | profile surfaces |

Outside the shell: `/login`, `/register`, `/s/:token` (share
preview), fallback `NotFoundPage` (its home button links to
`/files`).

Missing routes the plan requires: `/live`, `/live/:id`,
`/debates`, `/debates/:id`, a post detail route (e.g.
`/posts/:id`), and any contribution detail route.

## 3. Backend endpoint → frontend wrapper map

All paths are under `/api/v1`. "—" means no wrapper exists in
`crates/frontend/src/api.rs`.

### Posts, comments, reactions (`routes/posts.rs`)

| Endpoint | Wrapper |
|---|---|
| `GET /posts` | — |
| `POST /posts` | `create_post` |
| `GET /posts/{id}` | — |
| `PATCH /posts/{id}` | — |
| `DELETE /posts/{id}` | — |
| `GET /posts/{id}/comments` | — |
| `POST /posts/{id}/comments` | — |
| `PATCH /post-comments/{id}` | — |
| `DELETE /post-comments/{id}` | — |
| `PUT /reactions/{target_kind}/{target_id}` | — |
| `DELETE /reactions/{target_kind}/{target_id}` | — |

Note: reaction targets include posts, post comments, debates and
debate arguments (shared endpoint); the response is
`{ reactions: [{kind, count}], my_reaction }`.

### Social (`routes/social.rs`)

| Endpoint | Wrapper |
|---|---|
| `GET /users/{id}/profile` | `get_public_profile` |
| `GET /users/{id}/followers` | `list_followers` |
| `PATCH /me/profile` | — (`update_profile` patches `PATCH /me` display name only) |
| `GET /me/following` | `list_my_following` |
| `PUT /follows/{kind}/{id}` | `follow_target` |
| `DELETE /follows/{kind}/{id}` | `unfollow_target` |

### Libraries (`routes/libraries.rs`)

| Endpoint | Wrapper |
|---|---|
| `GET /libraries` | `list_libraries` (limit=100, no cursor) |
| `POST /libraries` | `create_library` (name+description only; visibility/membership_policy not sent) |
| `GET /libraries/{id}` | `get_library` |
| `PATCH /libraries/{id}` | — |
| `DELETE /libraries/{id}` | — |
| `POST /libraries/{id}/join` | `join_library` |
| `POST /libraries/{id}/leave` | `leave_library` |
| `GET /libraries/{id}/members` | `list_library_members` |
| `DELETE /libraries/{id}/members/{user_id}` | — |
| `GET /libraries/{id}/sections` | `list_library_sections` |
| `POST /libraries/{id}/sections` | — |
| `PATCH /libraries/{id}/sections/{section_id}` | — |
| `DELETE /libraries/{id}/sections/{section_id}` | — |
| `GET /libraries/{id}/responsibilities` | — |
| `POST /libraries/{id}/responsibilities` | — |
| `DELETE /libraries/{id}/responsibilities/{responsibility_id}` | — |
| `GET /libraries/{id}/content` | `list_library_content` (limit=200) |
| `POST /libraries/{id}/content` | — |
| `DELETE /libraries/{id}/content/{reference_id}` | — |
| `GET /libraries/{id}/join-requests` | `list_join_requests` (pending only) |
| `POST /libraries/{id}/join-requests` | `request_join_library` |
| `POST …/join-requests/{id}/approve` | `decide_join_request` |
| `POST …/join-requests/{id}/reject` | `decide_join_request` |
| `DELETE /libraries/{id}/join-requests/mine` | — |
| `GET /libraries/{id}/invitations` | — |
| `POST /libraries/{id}/invitations` | `invite_member` |
| `DELETE /libraries/{id}/invitations/{id}` | — |
| `GET /me/library-invitations` | `my_invitations` |
| `POST /me/library-invitations/{id}/accept` | `respond_invitation` |
| `POST /me/library-invitations/{id}/decline` | `respond_invitation` |
| `GET /me/library-join-requests` | — |
| `POST /libraries/{id}/transfer-ownership` | `transfer_ownership` |
| `PUT /libraries/{id}/cover` | `upload_library_cover` |
| `GET /libraries/{id}/cover` | — (cover rendered via `cover_url`) |
| `DELETE /libraries/{id}/cover` | — |

### Feed and discovery (`routes/feed.rs`, `routes/discovery.rs`)

| Endpoint | Wrapper |
|---|---|
| `GET /feed/discover` | `fetch_feed("discover", …)` |
| `GET /feed/following` | `fetch_feed("following", …)` |
| `GET /users/{id}/wall` | `fetch_wall` |
| `GET /libraries/{id}/wall` | `fetch_wall` |
| `GET /search/unified` | `unified_search` |
| `GET /discovery` | `fetch_discovery` (limit=5) |

### Live sessions (`routes/live.rs`) — no wrappers at all

`GET/POST /live-sessions` (filters `status`, `node_kind`+`node_id`),
`GET/PATCH/DELETE /live-sessions/{id}`,
`POST /live-sessions/{id}/start|end|cancel|join|leave`,
`GET/POST /live-sessions/{id}/messages`,
`DELETE /live-sessions/{id}/messages/{message_id}`.
Only the feed/discovery `LiveSummaryItem` DTO exists.

### Debates (`routes/debates.rs`) — no wrappers at all

`GET/POST /debates` (filters `status`, `node_kind`+`node_id`),
`GET/PATCH/DELETE /debates/{id}`,
`POST /debates/{id}/close|reopen|join|leave`,
`GET/POST /debates/{id}/arguments`,
`DELETE /debates/{id}/arguments/{argument_id}`.
Only the feed/discovery `DebateSummaryItem` DTO exists.

### Contributions and rights (`routes/contributions.rs`)

| Endpoint | Wrapper |
|---|---|
| `GET /contributions` | `fetch_contributions` (node filter only; `author_id`/`kind` unused) |
| `POST /contributions` | — |
| `GET /contributions/{id}` | — |
| `PATCH /contributions/{id}` | — |
| `DELETE /contributions/{id}` | — |
| `GET /nodes/{node_kind}/{node_id}/rights` | `get_rights` |
| `PUT /nodes/{node_kind}/{node_id}/rights` | `set_rights` |

### Trust (`routes/trust.rs`)

| Endpoint | Wrapper |
|---|---|
| `POST /reports` | `report_target` (category hardcoded `other`) |
| `GET /reports/mine` | — |
| `GET /moderation/reports` | — |
| `POST /moderation/reports/{id}/action` | — |
| `POST /moderation/targets/{kind}/{id}/action` | — |
| `POST /moderation/users/{id}/suspend` | — |
| `POST /moderation/users/{id}/unsuspend` | — |
| `POST /users/{id}/block` | `block_user` |
| `DELETE /users/{id}/block` | — (no unblock UI) |
| `GET /me/blocks` | — |

## 4. Reusable components

Shell and identity:

- `components/nav.rs`: `Nav` (sidebar, header, notifications
  popover, apps launcher, account menu with language/theme,
  storage card), `UserAvatar` (photo or initial fallback,
  self-hiding on error) — reusable for profile identity once it
  accepts a name-only variant.
- `components/icons.rs`: `Icon` (stroke icon set incl. `home`,
  `search`, `library`, `folder`, `video`, `comments`, `activity`,
  `star`, `share`, `clock`, `trash`, `gear`, `bell`, `list`,
  `grid`, `heart`), `Logo`.
- `components/search.rs`: `SearchBox` (header file search with
  Ctrl+K, recent list), `item_destination` (kind/category → route
  mapping, reusable for unified-search navigation).
- `components/upload_zone.rs`: `UploadZone`, `UploadsPanel`
  (global upload progress; preserve in shell work).

Social surfaces (in pages, to be extracted as they grow):

- `pages/feed.rs`: `FeedCard`, `PostComposer`, `WallList`,
  category tabs, discovery rail cards.
- `pages/libraries.rs`: library cards, `LibraryManage`, profile
  header markup, followers/following lists.

Content/file engine (do not replace):

- `components/file_browser.rs`: `FileBrowser`, `NodeContextMenu`.
- `components/dialogs.rs`: `Dialog`, rename/move/delete/versions/
  bulk dialogs, `DocumentPreview`, `NodeInspectorTabs`,
  `DetailsDialog`, `NodeDialogs`, `preview_kind`,
  `friendly_type_label` (reusable for attachment previews).
- `components/comments.rs`: `CommentsPanel` — **file** comments
  only; post comments need their own component.
- `components/share_dialog.rs`: `ShareDialog`, `RightsSection`.
- `components/activity.rs`: `ActivityTimeline` (audit events,
  distinct from social activities).
- `components/lightbox.rs`, `music_player.rs`, `video_player.rs`:
  media preview/playback.
- `components/date_picker.rs`, `sort_pill.rs`, `select_all.rs`,
  `file_name.rs`: small controls.
- `format.rs`: `format_size`, `format_short_date_ms`,
  `format_datetime_ms`. `i18n.rs`: `tr`/`tr_params`, locale
  context, RTL/LTR document application. `theme.rs`: light/dark/
  system. `click_outside.rs`: popover dismissal.

## 5. Backend contract gaps (exact; not fixed in this phase)

These are places where the existing API does not return what the
plan's UI needs. Each needs an explicit backend decision before
the corresponding UI phase; the frontend must not invent the data.

1. **No avatar on social summaries.** `ActorSummary` (feed),
   `PostSummary`/`PostView` author, `LiveSummary` host,
   `DebateSummary` creator, `ContributionSummary` author,
   `SuggestedPerson`, library members and followers carry id +
   name only — no `avatar_url`. Only the full profile DTO has one.
   Feed cards, comments, members and recommendations cannot show
   real avatars until summaries carry `avatar_url` (the avatar URL
   pattern `/api/v1/users/{id}/avatar` exists, but guessing it
   would render broken images for users without avatars; the
   `UserAvatar` initial fallback covers that only if the UI
   deliberately probes, which should be a documented decision).
2. **Thin attachment DTO.** `AttachmentView` is
   `{file_id, name, sharing_mode}` — no category/mime, size,
   thumbnail, or page count, so rich attachment previews (plan
   §5.2, UI reference file card) cannot be rendered from feed/post
   payloads alone. `NodeSummary` has category + size but no
   thumbnail either.
3. **Thin library summary.** `LibrarySummary` (feed/discovery/
   search) has no `cover_url`, description, or follower count, so
   recommended-library and library activity cards cannot show
   covers or descriptions without extra per-library fetches.
4. **Unified search hits carry no entity summary** except optional
   `library`/`node`. Post, live, debate, contribution and user
   hits are title+subtitle only; typed rich renderers (plan §5.9)
   need either summaries on the hit or detail fetches per hit.
   Navigation itself is possible from `kind`+`id` once detail
   routes exist.
5. **No post detail route contract issue, but no comments
   pagination**: `GET /posts/{id}/comments` takes only `limit`
   (default 200), no cursor. Same shape for live messages and
   debate arguments (limit only). Acceptable for UI-2/UI-5 if
   documented; long threads will truncate silently.
6. **List endpoints without cursors**: `GET /posts`,
   `GET /live-sessions`, `GET /debates`, `GET /contributions`,
   `GET /libraries` accept `limit` (clamped server-side) but no
   cursor/offset, so listing pages cannot paginate beyond the
   first page. Feed/walls/search do have cursors.
7. **No "my contributions / my live / my debates" filter**:
   contributions filter by `author_id` (usable with own id);
   live/debates have no host/creator/participant filter.
8. **Report form data is sufficient** (`category` enum
   copyright/abuse/spam/privacy/other + `details`), so the report
   form is a frontend-only gap. Likewise follow/join error
   surfacing is frontend-only; error codes are stable and
   localizable via `ApiError`.
9. **Profile editing**: `PATCH /me/profile` exists (bio/website)
   but is unwrapped; no contract gap.
10. **Timestamps are epoch ms** everywhere; there is no localized
    or relative-time formatter in the frontend (`format.rs` month
    names are English). UI-2 needs a localized formatter or a
    documented English-date fallback for ar and other locales.

## 6. Implementation checklist

### UI-1 — Design system and application shell

Done (PR #27; evidence `tests/e2e/shell.spec.ts`). Live/Debates/
Contributions nav entries shipped with real listing pages in
UI-5; no placeholder controls were ever added.

- [x] Consolidate tokens in `styles.css` (semantic color, type,
      spacing, radius, shadow, focus, layout widths; documented
      breakpoint scale); remove hardcoded colors from shell and
      Stage 2–4 CSS where a token fits; remove violet chips/tiles;
      keep gold accent, light primary, dark theme functional.
- [x] Reorganize sidebar: primary Home, Discover (`/search`),
      Libraries, My Files, Live, Debates, Contributions; secondary
      Activity, Favorites, Shared with me, Recent, Documents,
      Images, Music, Videos, Trash, Settings. Brand → `/home`.
      Preserve search, notifications, launcher, account/language/
      theme, upload panel, storage summary (de-emphasized).
- [x] Live/Debates/Contributions have no pages yet: either real
      listing pages on the existing list endpoints, or defer the
      nav entries to UI-5. No placeholder/decorative controls.
      (Decision recorded in the UI-1 PR.)
- [x] Responsive: desktop sidebar+content(+rail), tablet compact
      rail with accessible names, mobile one column + bottom nav
      (primary) + drawer (secondary), no horizontal overflow,
      ≥44px touch targets, logical properties, RTL/LTR,
      reduced motion, visible focus.
- [x] New strings in all 9 locale files, key sets synchronized.
- [x] Playwright: desktop nav, mobile bottom nav, drawer, no
      horizontal overflow, Arabic RTL, English LTR, keyboard focus.

### UI-2 — Feed and social interactions

Done (see `docs/implementation/ui-2-feed.md` for the record,
decisions, and remaining contract gaps). Post list/update/delete
wrappers were not needed by any UI-2 surface and remain for the
phase that needs them.

- [x] Wrappers: post get, post comments
      list/create/update/delete, reaction set/remove.
- [x] FeedCard: initials avatar (contract gap 1 stands),
      localized relative timestamp, attachment preview within
      gap 2, reaction and comment controls with pending/error
      states, more-actions.
- [x] Post detail route (`/posts/:id`) + dedicated
      post-comments component (separate from file
      `CommentsPanel`); comments also expand inline on cards.
- [x] Composer: searchable attachment picker, preview, publish
      feedback; file/folder/library association.
- [x] Report form (category + details) replacing hardcoded
      `other`; follow/join/report errors surfaced everywhere on
      the touched surfaces.

### UI-3 — Libraries and profiles

Done (see `docs/implementation/ui-3-libraries.md` for the
record, decisions, and remaining contract gaps).

- [x] Library Home hierarchy; sections as navigation/filter;
      content browser with navigation/preview; management area
      separated from public content.
- [x] Wrappers/UI: add/remove content, section CRUD,
      responsibilities, remove member, library settings/delete,
      invitation list/revoke, cancel join request, cover delete.
- [x] Profile header + shared identity component; render
      `avatar_url`; bio/website editing via `PATCH /me/profile`;
      loading/empty states; report control.

### UI-4 — Content-centric experiences

Done (see `docs/implementation/ui-4-content.md`).

- [x] File preview/details connected to social layer: owner/
      attribution, sharing mode + capabilities, related posts
      (`GET /posts?node_kind&node_id`), activity, comments,
      contributions, follow file, related live/debates
      (node-filtered lists). Respect server permissions; never
      infer download from visibility.

### UI-5 — Live, debates, search, discover

Done (see `docs/implementation/ui-5-live-debates-search.md`).

- [x] Wrappers for all live/debate/contribution endpoints;
      `/live`, `/live/:id`, `/debates`, `/debates/:id` pages
      (status, host/creator, participants, join/leave, messages/
      arguments, create/start/end/cancel, close/reopen; external
      join URL labelled external; no fake video).
- [x] Contribution list/detail/create/edit with provenance and
      rights; never imply upload proves ownership.
- [x] Unified search: typed renderers + navigation for all 8 hit
      kinds; filters; loading state. Discovery rail links.

### UI-6 — Quality assurance

Done (see `docs/implementation/ui-6-qa.md`; assertions, not
screenshots — no local browser in that environment).

- [x] Desktop/tablet/mobile + ar RTL/en LTR visual review;
      accessibility checks; regression coverage for upload/
      download, preview, sharing, file comments, favorites, trash,
      search, account/settings. Keep all existing tests.

## 7. Baseline test inventory

Playwright (`tests/e2e/`): `health`, `comments`, `review`, `sdk`,
`search`, `share`, `upload`, `views` specs with shared
`helpers/auth.ts` (register + UI login) and `helpers/api.ts`.
There is no shell/responsive/localization spec yet — UI-1 adds
one. CI jobs: lockfile, fmt, clippy, test, build, audit,
frontend (trunk), e2e (Playwright), sdk-node, sdk-php,
sdk-python.
