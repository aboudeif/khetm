# Debates — Design Contract (Stage 4)

Master plan §7.4. Implementation:
`crates/core/src/services/debates.rs`, migration
`0041_debates.sql`, routes under `/api/v1/debates`.

## Model

A debate is an independent social activity associated with one
file, folder, or library. Optional structured sides (0, or 2–6
labels) give positions participants join; arguments belong to the
debate, optionally to a side, with one reply level. Posting an
argument joins the debate implicitly. Closed debates accept no
new arguments or joins. Reactions (like/love/insightful, one per
user) apply to debates and arguments via the shared
`/reactions/{kind}/{id}` endpoints. Creating a debate records one
`debate_started` social activity (Debates feed tab, walls, search,
and the discovery `active_debates` rail read the same entity).

## Rules

- **Initiation/visibility** follows the live-session default for
  unresolved decision #3: anyone who can read/see the associated
  content — including publicly readable files they do not own
  (the plan's agreed direction) — may start a debate; visibility
  follows the content. Invisible debates answer `NotFound`
  everywhere, reactions included.
- **A debate never grants file access.** Referencing pages or
  portions in argument text is presentation, not permission.

## API

`POST/GET /debates` (filters: `status`, `node_kind`+`node_id`),
`GET/PATCH/DELETE /debates/{id}`,
`POST /debates/{id}/close|reopen|join|leave`,
`GET/POST /debates/{id}/arguments`,
`DELETE /debates/{id}/arguments/{argument_id}`.
Creation is rate-limited on the social-write budget. Every
mutation writes an audit event (`debate.*` catalogue category) in
the same transaction.
