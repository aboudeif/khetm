# Khetm — Phase UI-5: Live, Debates, Search and Discover

Implementation record for Phase UI-5 of the Frontend & UI
Remediation Plan (§3.6–3.8, §5.7–5.9, §6–§8, §9 UI-5, §10
Live/Debates + search, §11). Frontend only: every interaction
uses an existing backend endpoint; no backend change was
required. Contract gaps are documented below, not worked
around with invented data.

## What was built

- **Live pages** (`/live`, `/live/:id`, new `pages/live.rs`,
  replacing the UI-1 listing in `social_lists.rs`): listing
  with backend status filters (`scheduled`/`live`/`ended`/
  `cancelled`), host identity, viewer count, schedule,
  associated-content link (`/content/:id` or `/libraries/:id`)
  and external join link; a create form (association picker,
  title, description, optional schedule, optional external
  https join URL, optional presented page range). Detail:
  status, host, viewers, scheduled/started/ended times,
  presented range, associated content, join/leave (scheduled
  or live, non-host), session messages (list for any viewer;
  post only while live and participating; delete author/admin),
  and host/admin edit (scheduled only), start, end, cancel and
  delete controls. Control visibility derives reactively from
  the returned `is_host`/`is_participant` flags plus the
  session role for admins; the server remains the authority.
  **No fake streaming**: there is no in-platform video; the
  external join URL is labelled external, and a session
  without one says so.
- **Debate pages** (`/debates`, `/debates/:id`, new
  `pages/debates.rs`): listing with `open`/`closed` filters
  and a create form (association, title, description, optional
  2–6 structured sides). Detail: title/description, creator,
  status, sides with participant counts and the caller's side,
  participants/arguments counts, associated content, debate
  reactions, join/leave with side choice (rejoining switches
  side), arguments with one-level replies, per-argument side
  label, reactions and author/admin delete, and creator/admin
  edit, close, reopen and delete. Closed debates render the
  closed state and no composer/join; the server enforces it.
- **Contribution workflows** (`/contributions`,
  `/contributions/:id`, new `pages/contributions.rs` plus the
  reusable `components/contributions.rs` card + create/edit
  form): listing with backend kind filters; create from the
  listing (association picker), from a content page and from
  Library Home (association preset); optional attachment
  reference to one of the caller's files; detail with
  contributor, declared original author, source note,
  attachment, version link, associated content and the
  associated node's distribution-rights declaration (UI-4
  `RightsSection`: display for every reader, edit only for
  the node owner/admin, resolved reactively from the node
  DTO); author/admin edit and delete. Provenance copy states
  plainly that a contribution does not prove copyright and
  never makes the contributor the owner of the original.
- **Unified search completion** (`/search`): typed renderers
  for every kind the backend actually returns — `file`,
  `folder`, `library`, `user`, `post`, `live_session`,
  `debate`, `contribution` — each navigable to its detail
  destination (`/content/:id`, `/libraries/:id`, `/users/:id`,
  `/posts/:id`, `/live/:id`, `/debates/:id`,
  `/contributions/:id`). Type filters over the backend
  `UnifiedType` catalog (also presettable via `?type=` for
  rail see-all links), cursor pagination preserved,
  loading/empty/error-with-retry states, generation-guarded
  results. Access filtering stays server-side; the endpoint
  returns no private snippets and none are rendered.
- **Discover coherence**: the home recommendations rail now
  links live/debate rows to their detail pages (with host/
  creator names), every rail card has a see-all destination
  that is a real page (libraries, live, debates, search
  preset to files/people), empty rail cards no longer render
  bare headers, and follow actions keep their UI-2
  pending/error behaviour.
- **Card links**: feed live/debate/contribution cards, content
  page live/debate/contribution rows and Library Home
  contribution cards now open the detail pages instead of the
  listings.
- **API wrappers** (`api.rs`): typed wrappers for the existing
  live (get/create-full/update/transition/delete/join/leave/
  messages), debate (get/create-full/update/delete/close/
  reopen/join/leave/arguments) and contribution
  (get/create/update/delete, kind-filtered list) endpoints,
  plus status-filtered live/debate lists. DTOs extended with
  the fields the backend already returned (sides, reactions,
  `my_side_id`, presented range, ended/updated times, hit
  `created_at`).
- **Interaction quality** (§7): every mutation is
  single-flight with pending/disabled state and localized
  errors; successes adopt the server response or reload from
  the server; destructive actions use a two-step confirm;
  invisible records render the server's localized not-found
  error with no metadata (the honest permission-denied state).
- **Localization**: 66 new keys (`live.*`, `debates.*`,
  `contributions.*`, `social.*`, `search.subtitle`,
  `search.type.unknown`) in all 9 locales with matching
  placeholders, plus the pre-existing `search.type.*` set
  backfilled into the 7 lagging locales. The
  live/debates/contributions/social/search key sets are now
  identical across all 9 locales. RTL/LTR via logical CSS;
  tokens only in new CSS; responsive single-column detail
  pages.
- **Tests**: Playwright `tests/e2e/social-detail.spec.ts`
  (7 tests: live lifecycle/join/messages/external link +
  status filters; invisible live/debate/contribution
  not-found; debate participation/sides/arguments/replies/
  reactions/close-reopen; debate creation with sides;
  contribution create/kind-filter/edit/provenance/rights
  read-only-vs-owner/delete; unified search every-kind
  navigation + type filter + empty state; discovery rail
  detail links). Unit tests cover search destinations for
  every backend kind, thin-hit subtitle localization,
  associated-content routing and schedule/range parsing.
  Existing 65 e2e tests are untouched.

## Backend contract gaps (documented, not worked around)

1. **Thin search hits**: `UnifiedHit` carries only
   kind/id/title/subtitle (+ library/node summaries for those
   arms). Live/debate/contribution subtitles encode
   `"{status|kind} · {name}"` and people without a bio encode
   `"{count} followers"` as English text; the UI localizes
   the structured prefix and renders the name as returned.
   File subtitles carry a raw category and are not rendered
   (sharing mode/size from the node summary render instead).
   Structured fields on the hit would remove the parsing.
2. **No associated-content name on social DTOs**: live,
   debate and contribution records carry `node_kind`/`node_id`
   only, so associated links are labelled by kind and the
   destination page shows the real identity.
3. **List endpoints without cursors**: live, debates,
   contributions, messages and arguments take `limit` only;
   pages render the newest 50 (200 for messages/arguments)
   exactly as ordered.
4. **PATCH cannot clear fields**: live-session update treats
   absent/null `scheduled_at` and presented range as
   "unchanged", so the edit form cannot clear a schedule or
   range (the external join URL can be cleared via transport
   `none`). Contribution kind/association/attachment and
   debate sides are fixed at creation by their PATCH
   contracts; the edit forms carry only what the contract
   accepts.
5. **Association/attachment pickers**: no endpoint enumerates
   every associable node or attachable public file, so create
   forms pick from the caller's own files/folders (bounded
   cursor scan, as in the UI-2 composer) and visible
   libraries. Other users' public content is associable from
   its content page, where the association is preset. The
   server re-validates every association and attachment.
6. **Rights declarations are file/folder-only**: a
   library-associated contribution has no rights surface
   (the endpoint rejects library kinds); provenance still
   renders in full.
7. **No participant roster**: live/debate DTOs return counts
   and the caller's own participation, not participant lists,
   so pages show counts and host/creator identity only.
8. **Live transport** remains decision #9: external https
   join URL or nothing. No media stack, recording or
   in-platform playback is represented.

## Limitations

- Messages/arguments do not live-update; they reload after
  the caller's own mutations and on navigation (no polling or
  push transport exists in the backend contract).
- The create forms on the listing pages associate with the
  caller's own content or a visible library (gap 5); hosting
  around another user's public file starts from that file's
  content page.
