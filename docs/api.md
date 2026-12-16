# Khetm API — contracts & limitations

Base: `/api/v1`. The legacy `/v1` prefix was removed (404 with the
standard error body). `API-COVERAGE.md` at the repo root is an
inherited Open Drive document and is **not** the Khetm contract;
this file plus the route modules are.

## Envelope & errors
Success: `{data, meta: {request_id, ...}}`. Paginated lists put
items in `data` and `next_page_token` in `meta`. Errors:
`{error: {code, message, details?, request_id}}` — `code` is the
stable contract; `message` is a localization key, never internal
detail, a path, or a secret. Every response carries `X-Request-Id`.

## Authentication
- Session cookie (web UI) + CSRF double-submit header on mutations.
- `Authorization: Bearer <api-jwt>` (1 h, issued at login).
- `X-API-Key` with scopes (`files:read`, `files:write`,
  `files:share`, `uploads:create`, …). Account-surface endpoints
  (settings, export, deletion, dashboard) reject API keys.
  A key may be confined to a root folder: non-file surfaces answer
  403, nodes outside the root answer 404 (no existence oracle).
- Anonymous: read-only Public content, public libraries/profiles/
  posts, Discover feed, unified search (permission-filtered).
  Download/Print are never implied by Public read.

## Pagination
Cursor pagination on growing collections: `?page_size=` (default
100, clamped to 1000) and `?page_token=` (opaque; invalid tokens
answer `422 pagination.invalid_token` — restart from page one).
Ordering is stable `(created_at, id)` unless documented otherwise
(library sections: `(position, id)`; members/join-requests/
invitations/responsibilities: arrival order). No offset pagination.
Bounded-by-design lists (dashboard recents, classification labels,
share lists for one node) return small fixed sets by contract.

## Idempotency
`POST /posts` honours `Idempotency-Key` (8–128 printable ASCII):
the first response is stored for 7 days and replayed for repeats
with the same key; concurrent same-key requests wait and replay.
tus upload creation is idempotent via its own key. Reactions and
follows are naturally idempotent (set semantics).

## Rate limits (429 + `Retry-After`)
Login 5/15 min per IP; registration 10/hour per IP (tunable);
search + email lookup 120/min per user; upload creation 60/hour
per user; social writes (live/debate/contribution/report creation)
120/min per user. JSON API requests time out at 60 s; uploads,
downloads and media streaming are exempt.

## Updates (tri-state PATCH)
Optional fields distinguish absent (unchanged), explicit `null`
(clear) and value (set). Clearing a non-nullable field is a
validation error. Some fields are fixed at creation by design:
debate kind/association/sides, contribution kind/association.

## Known limitations
- No participant roster endpoint for live sessions/debates
  (counts only) — unresolved decision, see docs/decisions.md.
- Library management pickers in the UI load the first members
  page for select lists (API itself is fully paginated).
- Activity/jobs/own-shares listings for a root-confined API key
  may surface metadata (names/ids) for nodes outside the root;
  the nodes themselves are unreachable. Documented, not hidden.
- Search hits for posts/live/debates/contributions carry
  structured summaries; Arabic search quality is unreviewed.
- Following lists for other users are not exposed (`/me/following`
  only) — agreed scope, not a bug.
