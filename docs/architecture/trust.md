# Trust: Reports, Moderation & Blocking — Design Contract (Stage 4)

Master plan §10. Implementation:
`crates/core/src/services/trust.rs`, migration `0043_trust.sql`,
routes under `/api/v1/reports`, `/api/v1/moderation`,
`/api/v1/users/{id}/block`, `/api/v1/me/blocks`.

## Reports

Anyone may report a file, folder, library, user, post, live
session, debate, or contribution as `copyright`, `abuse`, `spam`,
`privacy`, or `other`, with details. One open report per reporter
per target (re-reporting returns the existing row). Reporters see
their own reports and outcomes; the queue is admin-only.
Reporting content you cannot see is allowed (you may have seen it
elsewhere); nonexistent targets are rejected.

## Moderation

Admins act on a report or directly on a target:
`dismiss`, `restrict`, `unrestrict`, `remove`, `restore`.

- **Restrict** sets the blocked state: files/folders via the
  permission engine, libraries via `libraries.is_blocked`
  (admin-only visibility; library-derived read grants and
  library-subject rules stop applying). Denial is immediate on
  every path — preview, download, feed, search, discovery —
  including for the owner. Restricted content cannot bypass
  checks (Stage 4 acceptance, tested on single + batched paths).
- **Remove** soft-deletes (post/live/debate), trashes + blocks
  (file/folder), blocks (library — no soft delete exists), or
  marks `removed` (contribution, admin-visible only).
- **Restore** reverses remove/restrict.
- **Suspend / unsuspend** (user targets, gap closure): suspension
  revokes live sessions, blocks login and every credential path
  (session, API JWT, API key — checked in `AuthService`), and hides
  the account's content from other users through the permission
  engine (`owner_suspended` fact, single + batched paths), feed,
  discovery, and profile. Nothing is deleted; unsuspension
  restores access exactly. Admins and the acting moderator cannot
  be suspended. Convenience routes:
  `POST /moderation/users/{id}/suspend|unsuspend`; the same actions
  work through report/target moderation and are recorded in
  `moderation_actions` + audit (`admin.user_suspended` /
  `admin.user_unsuspended`).

Every action lands in `moderation_actions` plus the audit log
(`moderation.action`) in the same transaction as the change, so
moderation is auditable. Dispute procedure (who moderates,
timelines, appeals) is unresolved decision #10 — this is the
mechanism, not the policy. The plan is explicit that user
responsibility alone does not eliminate platform obligations;
rights declarations (contributions.md) are attribution data and
disputes flow through here.

## User blocking

Blocking is mutual invisibility + interaction denial:

- The permission engine denies content access across a block in
  either direction (grants and Public mode included; admins
  excepted; own content unaffected).
- Follows and post comments across a block are rejected.
- Feeds hide blocked actors' activities; people search hides
  blocked users.
- Blocking deletes nothing; unblocking restores access.

## API

`POST /reports`, `GET /reports/mine`,
`GET /moderation/reports?status=`,
`POST /moderation/reports/{id}/action`,
`POST /moderation/targets/{kind}/{id}/action`,
`POST|DELETE /users/{id}/block`, `GET /me/blocks`.
Report creation is rate-limited on the social-write budget.
