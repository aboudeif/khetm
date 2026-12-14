# Live Sessions — Design Contract (Stage 4)

Master plan §7.3. Implementation: `crates/core/src/services/live.rs`,
migration `0040_live_sessions.sql`, routes under `/api/v1/live-sessions`.

## Model

A session is associated with exactly one file, folder, or library
and moves `scheduled → live → ended`, or `scheduled → cancelled`.
The host is a participant from creation; viewers join/leave while
scheduled or live (idempotent); ending clears presence. Discussion
messages require a live session and current participation; reading
them follows session visibility. Starting records one
`live_started` social activity (Live feed tab, walls, search, and
the discovery `live_now` rail all read the same row/entity).

## Load-bearing rules

- **Presentation never grants file access** (§7.3). Starting,
  joining, or viewing a session changes nothing in the permission
  engine. `presented_from`/`presented_to` are presentation
  metadata (page/portion range) only. A viewer of a session around
  a Public file still cannot download it without a download allow
  source; a session around a Selected file is invisible to anyone
  who cannot read the file. Covered by tests.
- **Visibility follows the associated content** (host/admin always).
  Invisible sessions answer `NotFound` on every endpoint, including
  join and messages — no existence oracle. Feed, unified search,
  and `live_now` re-evaluate the same rule live, so revoking
  content access hides the session everywhere immediately.

## Unresolved decisions — documented defaults

- **#3 Initiation on Selected files:** anyone who can read/see the
  content may host a session around it (not only the owner), and
  visibility follows the content. If Abdallah decides public-only
  initiation, the change is one check in `create_session`.
- **#9 Transport & recording:** no media stack is built.
  `transport_kind` is `none` (session domain only) or `external`
  with an https `join_url` (provider-agnostic meeting link). This
  is the seam a future WebRTC/HLS transport plugs into; the join
  URL is only ever returned to viewers who may see the session.
  Nothing is recorded; recording policy is undecided.

## API

`POST/GET /live-sessions` (filters: `status`, `node_kind`+`node_id`),
`GET/PATCH/DELETE /live-sessions/{id}` (PATCH scheduled only,
host/admin), `POST /live-sessions/{id}/start|end|cancel|join|leave`,
`GET/POST /live-sessions/{id}/messages`,
`DELETE /live-sessions/{id}/messages/{message_id}`.
Creation is rate-limited on the social-write budget. Every
mutation writes an audit event (`live.*` catalogue category) in
the same transaction.
