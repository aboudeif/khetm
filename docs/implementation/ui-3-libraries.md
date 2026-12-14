# Khetm — Phase UI-3: Libraries and Profiles

Implementation record for Phase UI-3 of the Frontend & UI
Remediation Plan (§3.4–3.5, §5.4, §5.6, §6–§8, §9 UI-3, §10
Libraries + Profiles, §11). Frontend-only; no backend change was
needed — every interaction uses an endpoint that already existed.
Backend contract gaps are documented below, not worked around
with invented data.

## What was built

- **Library discovery** (`/libraries`): server-side search over
  the existing `GET /libraries?q=` (name/description substring)
  and an all/mine filter (`mine=true`); the endpoint takes
  `limit` only, so the newest 100 matches render as ordered.
  Cards show cover (or an identity placeholder), name,
  description, localized visibility + membership policy, and
  member/section/content counts — only fields the DTO returns.
  The DTO carries no follower count and no `is_following`, so
  follow state is seeded from `GET /me/following?kind=library`
  (real data) and toggled through the shared `FollowButton`.
  Join / request / cancel-request / leave / invitation-only
  states render from returned membership state. Pending
  invitations and the caller's own pending join requests (with
  cancel, `DELETE …/join-requests/mine` +
  `GET /me/library-join-requests`) appear above the grid.
  Creation now sends visibility and membership policy, not just
  name/description.
- **Library Home** (`/libraries/:id`, plan §5.4 hierarchy):
  cover + identity, name/description, visibility/policy chips,
  member/section/content counts, created date, membership
  actions, follow/unfollow, report; sections navigation;
  content browser; activity wall (existing `WallList` + member
  composer); contributions list; members; then a visually
  separated management area. Loading, empty and error states on
  every list; no silent failures remain on these surfaces.
- **Sections as navigation**: All / each section / Unsectioned
  pills filter the content browser through the server's
  `section_id` filter (`none` = unsectioned). Sections remain
  one level; there are no nested libraries or sections.
- **Content browser**: rich preview rows reusing `NodePreview`
  (type badge/icon, name, localized sharing mode, section chip,
  added date, navigation to the node's existing file/folder
  view) instead of the plain table, plus a name filter over the
  loaded slice. Only references the caller can read are returned
  by the server, so Selected content metadata never leaks to
  non-members. Remove controls render only for the node owner,
  library owner/admin, or the responsible for the reference's
  scope (mirroring backend `manages_scope`; the server
  re-checks).
- **Add content** (members): searchable picker over the
  caller's own files/folders, reusing the composer picker
  pattern and bounds (cursor scan, 10 pages × 100, 20 results,
  truncation notice), with a target-section select defaulting
  to the section being browsed. The library references the
  node; it never owns it. Private nodes are rejected by the
  server and the localized error is shown; Selected/Public
  rules are server-enforced exactly as documented in
  `docs/architecture/libraries.md`.
- **Management area** (separated, authorized scopes only):
  section create (owner/admin/whole-library responsible),
  rename (whole or that section's responsible), confirmed
  delete (whole only; references become unsectioned); join
  request approve/reject, invite by email, pending-invitation
  list + revoke (whole-library managers); responsibilities
  list/assign (whole library or one section)/remove and member
  removal (owner/admin); library settings — name, description,
  visibility, membership policy — cover upload/delete,
  ownership transfer with confirmation, and confirmed library
  deletion (referenced originals are never deleted). A section
  responsible sees only section management for their scope; a
  plain member or non-member sees no management area. Admins
  are recognized from the session role, matching backend
  `manages_whole`.
- **API wrappers** (`api.rs`): `list_libraries(query, mine)`,
  `create_library` with visibility/policy, `update_library`,
  `delete_library`, section create/update/delete,
  responsibilities list/assign/remove, content list with
  section filter, add/remove content, remove member, cancel
  join request, my join requests, invitation list/revoke,
  cover delete, `update_my_profile` (`PATCH /me/profile`),
  `list_my_following(kind)`, `unblock_user`, `list_my_blocks`.
  DTOs now keep fields the backend already returned:
  `responsible_section_ids`, section description/position,
  content `node_owner_id`/`added_by`/`created_at`, member
  `joined_at`/`responsible_section_ids`, profile `created_at`.
- **Profiles** (`/users/:id`, new `pages/profile.rs`): rich
  header rendering the returned `avatar_url` with initials
  fallback (including image-load failure), display name, bio,
  website, follower/following/library counts, member-since
  date, follow/unfollow (count refreshes after a confirmed
  toggle), block/unblock, and the UI-2 report form. Own
  profile: bio/website editing via `PATCH /me/profile` with
  pending/error/saved states. Profile information is a card
  separated from the personal wall below. Loading/empty/error
  states on profile, followers and following pages; the
  following list filters by kind through the backend `kind`
  parameter.
- **Reusable identity**: `PersonIdentity` (avatar + name +
  profile link) and `ActorAvatar` (real `avatar_url` where the
  DTO returns one, initials otherwise) in
  `components/social.rs`, now used in feed cards, post page,
  post comments, recommendations, members, join requests,
  invitations, responsibilities, contributions, followers and
  following. `FollowButton` moved from the feed page into
  `components/social.rs` and is shared by rail, libraries and
  profiles. Library visibility/membership-policy labels are
  localized helpers next to `sharing_mode_label`; raw enum text
  is never rendered.
- **Interaction quality (§7)**: every mutation is single-flight
  with a pending/disabled state, a localized error on failure
  (never raw server text), and a state refresh on success.
  Destructive actions (section/member/library deletion,
  ownership transfer) require an inline confirmation.
- **Localization**: 86 new keys in all 9 locale files with
  matching placeholders, plus the 33 pre-existing `libraries.*`
  keys backfilled into the 7 lagging locales (fr/es/de/pt/tr/
  ru/hi, plus `nav.search`/`search.type.folder` used by the
  new surfaces) and the pre-existing missing `common.back`
  added to en/ar. `libraries.*`, `profile.*`, `social.*` and `trust.*`
  key sets and placeholders are now identical across all 9
  locales. RTL/LTR via logical CSS properties; tokens only in
  new CSS; touch targets use `--touch-target`.
- **Tests**: Playwright `tests/e2e/libraries.spec.ts` (creation,
  discovery search/filter, follow/unfollow, join/leave,
  approval request/cancel/approve, invitation accept, section
  navigation, content add + navigation, owner vs section-
  responsible management visibility) and
  `tests/e2e/profiles.spec.ts` (profile navigation, personal
  wall, follow/unfollow, followers list, bio/website editing,
  following kind filter, report verified against
  `GET /reports/mine`, block/unblock, self-profile controls).
  Existing feed/shell specs are untouched. A unit test covers
  the management-scope mirror of the backend rules.

## Backend contract gaps (documented, not worked around)

1. **No `is_following` / follower count on the library DTO**
   (audit gap 3 stands for summaries too): follow state is
   seeded from `GET /me/following?kind=library`; no follower
   count is shown for libraries because none is returned.
2. **Library/section content counts include unreadable
   references**: `content_count` counts every reference,
   including Selected content a non-member cannot read, while
   the content list itself correctly omits those references.
   The UI renders the returned counts (as before); making the
   counts readable-only is a backend decision.
3. **No other-user following or owned-libraries list**: only
   counts are returned on the profile, so the profile shows
   counts (followers link to the real followers list) and the
   following list remains self-only (`/me/following`).
4. **No block state on the profile DTO**: block state is read
   from `GET /me/blocks`; unblock uses the existing
   `DELETE /users/{id}/block`.
5. **No `avatar_url` on social summaries** (audit gap 1
   stands): identity components render initials except on the
   full profile, the one DTO that returns `avatar_url`. No
   avatar URL is ever guessed.
6. **No attachable/addable-nodes endpoint**: the add-content
   picker searches the caller's own files/folders (bounded
   scan, documented). Other users' Public nodes remain addable
   through the API by a scope manager but are not listed.
7. **List endpoints without cursors** (audit gap 6 stands):
   libraries (100), content (200), members, followers and
   following (200) render the first page exactly as ordered.

## Limitations

- Contribution workflows (create/edit/detail) remain Phase
  UI-5; the Library Home lists contributions with attribution.
- The Library Home body and profile header mount once per id
  (live fields read the DTO signal reactively), and every load
  is generation-guarded, so refreshes never dispose form state
  mid-interaction or let a stale fetch overwrite a newer one.
  Management panel gates use the scope at mount time; a scope
  upgrade mid-session appears on the next page load.
- Cover upload is owner/admin only, matching the backend;
  whole-library responsibles do not see settings/cover
  controls.
