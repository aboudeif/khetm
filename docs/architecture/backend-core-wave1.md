# Backend core contracts (production-ready Wave 1)

This document records the backend contracts completed in Wave 1 of the
production-ready programme. The backend is the authority for
authentication, authorization and permissions; frontend hiding is never
a security boundary.

## Admin bootstrap (B-01)

A fresh deployment has no administrator, and the first registrant is
**never** silently made admin. Provision the first admin in one of two
explicit ways:

1. **Environment bootstrap.** Set both variables before first
   registration, then register with that email while presenting the
   token in the `admin_bootstrap_token` field of
   `POST /api/v1/auth/register`:

   - `KHETM_ADMIN_EMAIL` — the email that may claim admin.
   - `KHETM_ADMIN_BOOTSTRAP_TOKEN` — a secret of at least 32
     characters.

   (`OPEN_DRIVE_ADMIN_EMAIL` / `OPEN_DRIVE_ADMIN_BOOTSTRAP_TOKEN` are
   accepted as fallbacks.) Setting only one of the pair, or a token
   shorter than 32 characters, fails startup. The token is honoured
   only while no admin exists; afterwards it no longer promotes and
   registration presenting it fails generically. Remove both variables
   after provisioning. The token is never logged or stored.

2. **CLI promotion.** With shell access to the server host, run the
   server binary once with `--bootstrap-admin <email>` to promote an
   already-registered account, then start it normally.

## Permissions (B-03)

Seven capabilities — Read, Download, Comment, Broadcast, Debate,
Share, Print — are evaluated centrally for files and folders.
Precedence: Blocked (moderation) highest, then explicit Allow
overrides every Deny, then explicit Deny overrides defaults. "No Rule"
is not Deny. Follow never grants Read.

Defaults when no rule exists:

- Read: owner/admin, recipient grant, library-derived access for
  Selected content, or Public mode.
- Download: explicit Download Allow (or owner/admin/grant). Public
  does not imply Download.
- Comment / Broadcast / Debate: any authenticated reader, including
  readers of Selected content. An explicit Deny revokes the default.
- Share: owner/admin only, unless an explicit Share Allow extends it.
  Share governs creating share links and recipient grants; changing
  sharing mode or permission rules remains owner/admin administration.
- Print: follows Download Allow; an explicit Print Allow grants print
  without download, and an explicit Print Deny overrides the
  download-derived default. `GET /api/v1/files/{id}/print` serves the
  file inline only when Read and Print both hold. Folder print is not
  supported and never bypasses Download.

Anonymous visitors are read-only: Comment, Broadcast, Debate and Share
always require authentication, even with a public Allow rule.

Contribution creation requires an authenticated actor who can see the
associated content; it is not gated on Comment or Debate.

## Anonymous Public read

Public content is readable without an account through read-only paths:
posts, live sessions and messages, debates and arguments,
contributions, profiles and follower lists, Discover and public
walls, unified search/discovery, public libraries (list, detail,
members, sections, content, cover), node libraries, public file/folder
detail, inline preview, thumbnails, file comments and avatars.
Private and Selected content, members-only libraries, and
blocked/suspended content never leak to anonymous callers. Download
and Print remain separate capabilities: an anonymous caller can only
download or print when an explicit public Allow grants it. All
mutations require authentication.

Standalone posts are public social content and are readable
anonymously.

## Node libraries (B-06)

`GET /api/v1/nodes/{kind}/{id}/libraries` lists the libraries that
reference a file or folder, restricted to libraries visible to the
caller (public, caller's memberships, or admin). Anonymous callers see
public libraries only. A node the caller cannot read answers 404.

## DTO enrichment (B-07)

- Social summaries carry `avatar_url` (users) or `cover_url`
  (libraries); library summaries add description, owner identity and
  follower count.
- `AttachmentView` carries owner, MIME type, category, size,
  thumbnail reference/status and `page_count`. Page count is extracted
  for PDFs during text extraction and is `null` when unknown (other
  formats, or files not yet re-extracted); it is never fabricated.
- Node summaries and file/folder DTOs carry owner identity, follow
  state and follower count. Folders are not followable, so their
  follow fields are `false`/`0`.
- Unified search hits embed the structured summary for their kind
  (`actor`, `post`, `live`, `debate`, `contribution`, `library`,
  `node`) in addition to title/subtitle.

## Cursor pagination (B-08)

List endpoints accept `page_size` (and legacy `limit`) plus an opaque
`page_token`, and return the standard envelope with `data` as the item
array and `meta.next_page_token` for the next page (`null` at the
end). Ordering is stable `(created_at, id)`; visibility-filtered lists
scan in bounded batches so pages do not silently underfill and walks
have no duplicates or skips. Covered: libraries, library members,
posts, post comments, live sessions, live messages, debates, debate
arguments, contributions, following, followers, reports, appeals,
moderation actions, node libraries and attachable files (notifications,
feed, search, files and activity were already cursor-paginated).

Contract change: live-session and debate lists now order by creation
time, not by scheduled/start time or latest-argument activity, so
pages cannot reshuffle mid-walk.

Not yet paginated: library content, library join
requests/invitations, responsibilities, sections and blocks.

## Social notifications (B-09)

Kinds: `social.follow`, `post.comment`, `post.reaction`,
`library.invitation`, `library.join_request`, `library.membership`,
`live.started`, `debate.started`, `debate.argument`,
`contribution.created`, `moderation.outcome`, `moderation.appeal`,
plus the pre-existing `comment.reply`, `comment.mention`,
`comment.top_level` and `share.granted`.

Each notification carries the actor, a navigation target
(`target_kind`/`target_id`), read/unread state, and — only while the
recipient can still reach the target — a `navigation_path`. When
access has been revoked, `target_accessible` is `false` and the path
is withheld. Self-notifications are suppressed, per-kind preferences
are honoured, and notifications are not sent across a user block.
Moderation notifications contain no report or claimant details.

## Related posts and attachable discovery (B-10, B-11)

The node-filtered post list includes posts that merely attach the
file, not only posts explicitly associated with it.

`GET /api/v1/attachable-files?q=&page_size=&page_token=` searches
files the caller may attach: their own live files plus other users'
Public live files (admins also see others' files, matching attachment
validation). Trashed and blocked files are excluded. Authentication is
required.

## Tri-state updates (B-12)

PATCH-style update bodies distinguish three states per optional field:
absent = leave unchanged, explicit `null` = clear, value = set.
Applied to live sessions (including `scheduled_at`, presented range
and `join_url`; clearing `join_url` on an external session downgrades
the transport to `none`), debates, contributions, libraries, library
sections and profiles. Clearing a non-nullable field (for example a
title) is a validation error; clearing a description-like field stores
an empty string.

## Moderation backend

Report targets: file, folder, library, user, post, post comment, file
comment, live session, live message, debate, debate argument and
contribution. The admin queue, restrict/unrestrict, remove/restore and
suspend/unsuspend are implemented; for comment-like targets restrict
maps to removal/hiding and unrestrict to restore.

Copyright reports require structured intake: claimant name, claimant
contact and the original work, with an optional evidence URL. A claim
is a claim, not proof of legal ownership. Claimant contact is
moderation-only and is never exposed to the reported user or in
notifications.

Appeals: the affected owner/author (or suspended user) may appeal a
moderation outcome (`POST /api/v1/appeals`); a duplicate open appeal
returns the existing one. Admins decide via
`POST /api/v1/moderation/appeals/{id}/decision`; approval reverses the
latest reversible action (remove→restore, restrict→unrestrict,
suspend→unsuspend), otherwise the decision is recorded and a moderator
acts explicitly. `GET /api/v1/moderation/actions` exposes the audit
trail to admins with target/moderator/action filters. No automatic
repeat-infringement policy is implemented; that remains a product
decision, with report/action history available to admins.

## API-key root-folder confinement

An API key bound to a root folder is confined to that subtree on
general routes, not only upload-token minting. Only node/file/folder,
trash, search, uploads, shares, jobs and activity surfaces are
reachable; social, library, account, notification, moderation, post,
live, debate, contribution, feed, discovery, user and playlist
surfaces are denied. Node ids outside the subtree answer 404, listing
without a parent lists the confinement root, and create/move/search
results stay inside the subtree. Bulk body id lists (trash
restore/delete, multi-node ZIP) are checked per id. Known limitation:
activity, jobs and own-shares listings can still surface metadata
(names/ids) for nodes outside the subtree, though the nodes themselves
cannot be read or acted on through the confined key.
