# Khetm — Phase UI-4: Content-Centric Experiences

Implementation record for Phase UI-4 of the Frontend & UI
Remediation Plan (§5.5, §6–§8, §9 UI-4, §10, §11). Mostly
frontend; one small backend correction was genuinely required
and is flagged explicitly below. Backend contract gaps are
documented, not worked around with invented data.

## What was built

- **Content page** (`/content/:id`, new `pages/content.rs`):
  one file or folder with its social context. The node loads
  through the existing `GET /nodes/{id}`; an invisible node
  answers not-found and renders that localized error with no
  metadata. The body mounts once per id (generation-guarded
  load), so refreshes never dispose form state mid-interaction.
  This extends the existing preview/details experience — the
  file-management engine (`FileBrowser` + `NodeDialogs`) is
  untouched, and the inspector details tab now links here
  (`inspector-open-content`).
- **Preview**: images inline (lightbox thumbnail, failure
  fallback), video/audio through the existing inline content
  endpoint (read access only), documents through the existing
  `DocumentPreview`, folders/other types an honest placeholder.
  The document preview's download fallback is now gated on the
  reported `can_download` capability instead of always offered.
- **Owner and attribution**: `owner_id` and `sharing_mode` were
  already on the server node DTO; the frontend `FileItem` now
  keeps them. The owner's name/avatar come from the public
  profile endpoint (the DTO carries no name; failure shows a
  localized error with retry, never a guess). The rights
  declaration renders for every reader; the edit form renders
  only for the node owner or an admin (`RightsSection`
  `editable` prop, also applied in the Details dialog), with
  pending/error states. A declaration is attribution data, not
  a copyright determination.
- **Sharing mode and capabilities**: the localized sharing
  mode plus exactly the capabilities the server reports
  (`capability_keys`: read always — the DTO only loads for a
  reader — plus download/comment/favorite/share/rename/move/
  delete/restore as flagged). Nothing is inferred from the
  sharing label; when download is not granted the page says so
  explicitly and offers no download control.
- **Follow file** (files only): seeded from
  `GET /me/following?kind=file` (UI-3 pattern; the DTO carries
  no follow state), toggled through the shared `FollowButton`
  with pending/error states. Favorite toggle likewise follows
  the reported capability. Report renders for non-owners.
- **Related posts**: `GET /posts?node_kind=&node_id=` (new
  `list_node_posts` wrapper) with author identity, relative
  time, body, attachment previews, reactions, comment count
  and the canonical `/posts/:id` link. The existing
  `PostComposer` is wired with the node association as the
  composer entry point; publishing reloads the list from the
  server. Post comments stay separate from file comments.
- **File comments**: the existing `CommentsPanel` is a
  first-class section (files only), now with loading/empty/
  error-with-retry states and single-flight pending + localized
  errors on submit, reply, resolve/reopen, edit and delete
  (previously several of these failed silently).
- **Activity**: the existing per-file `ActivityTimeline`
  (audit timeline, read-access gated server-side) as a section
  for files.
- **Contributions**: node-filtered list with kind, contributor
  identity, declared original author, source note, attachment
  preview and a link to `/contributions`. Create/edit/detail
  remain Phase UI-5.
- **Live sessions and debates**: node-filtered summary lists
  (status, host/creator identity, viewers or
  participants/arguments, scheduled time, external join URL
  labelled external — no streaming is implied) linking to
  `/live` and `/debates`, plus a minimal create entry point
  (title + description, node association preset, single-flight
  with pending/error/success, list reloads from the server).
  Detail/join/arguments/messages remain Phase UI-5.
- **Safe navigation**: post attachments, feed/library node
  previews, post association links and unified-search
  file/folder hits now open the content page, which re-checks
  read access server-side (previously attachments pointed at
  `/files?select=…`, a dead end for another user's public
  file). Every section list is visibility-filtered by its
  endpoint; invisible content is not rendered and its metadata
  never appears.
- **Details grid extraction**: `NodeDetailsGrid` is shared by
  the inspector tabs and the content page, so metadata renders
  identically in both.
- **Localization**: 32 new `content.*` keys in all 9 locales
  with matching placeholders, plus the pre-existing `rights.*`
  (13) and `files.favorite_add/remove` keys backfilled into
  the lagging locales. `content.*` and `rights.*` key sets are
  identical across all 9 locales. RTL/LTR via logical CSS
  properties; tokens only in new CSS; responsive preview caps.
- **Tests**: Playwright `tests/e2e/content.spec.ts` (public
  reader social context: preview, sharing/capabilities,
  download-unavailable, read-only rights, follow file, related
  post + composer publish, contributions/live/debate lists,
  debate + live create entry points, file comment, owner
  editable rights; private content invisibility; owner
  download/favorite/search-navigation/trash regression spot
  checks). The library content-navigation expectation now
  targets `/content/:id`. Unit tests cover capability-key
  reporting and status/kind label guards. Existing specs are
  otherwise untouched.

## Backend change (flagged, smallest required)

`GET /nodes/{id}` and node listings reported **owner
capabilities** to a caller who reads through Public mode, a
library membership, or a permission rule without a grant: the
DTO claimed rename/move/delete/share/download the server would
refuse, and Public read implied download in the UI. Displaying
"capabilities as the server reports" (plan §5.5) was therefore
impossible without this fix.

- `Capabilities::for_reader_file` / `for_reader_folder`
  (`crates/core/src/services/files.rs`): comment/favorite
  follow read access (their services require read only),
  download is the permission engine's separate Download
  decision, everything else owner-only.
- `get_item` and `apply_grant_capabilities` now assign reader
  capabilities when no grant role resolves, instead of keeping
  the owner flags. Owner, admin and grant paths are unchanged.
- Covered by a new core test
  (`public_reader_gets_reader_capabilities_not_owner_flags`):
  a Public file's reader gets comment/favorite, no download,
  no owner actions, with `owner_id`/`sharing_mode` on the DTO.

No schema, migration, or endpoint changes.

## Backend contract gaps (documented, not worked around)

1. **No libraries-referencing endpoint**: nothing lists the
   libraries that reference a node, so the content page has no
   "in libraries" section. The data exists
   (`library_content_references`); a visibility-filtered
   `GET /nodes/{kind}/{id}/libraries` would close this. Not
   plan-mandated for UI-4, so no backend addition was made.
2. **Related posts match association only**: `GET /posts`
   filters on the post's `node_kind`/`node_id`; a standalone
   post that merely attaches the file is not returned. The
   composer creates associated posts, so the entry point and
   the list agree.
3. **No owner name/avatar on the node DTO**: only `owner_id`;
   the page resolves identity through the public profile
   endpoint (one extra request, error state included).
4. **No follow state / follower count on the node DTO**:
   follow state is seeded from `/me/following?kind=file`; no
   follower count is shown because none is returned. Folder
   follow does not exist (follow kinds are user/library/file),
   so folders render no follow control.
5. **File comments and file activity are file-only**: folders
   render neither section (no folder comment/timeline
   endpoint exists).
6. **List endpoints without cursors**: related posts,
   contributions, live sessions and debates take `limit` only;
   the page renders the newest 50 exactly as ordered.
7. **Activity is the audit timeline**: `GET /files/{id}/activity`
   is the per-file audit log (read-access gated), not the
   social activity stream; there is no node-filtered social
   feed endpoint. The section is labelled Activity and reuses
   the existing timeline component unchanged.

## Limitations

- Contribution workflows and live/debate detail pages remain
  Phase UI-5; the create entry points here produce records
  visible in the lists and on this page.
- Unified-search hits for posts/live/debates/contributions
  still render without a destination (Phase UI-5); file/folder
  hits now open the content page.
