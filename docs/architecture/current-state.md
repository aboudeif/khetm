# Khetm — Current State (2026-12-16, after Wave 3)

## Stack
- Rust workspace: `crates/core` (services, permission engine,
  auth, storage, jobs), `crates/server` (Axum 0.8 routes/middleware),
  `crates/frontend` (Leptos CSR/WASM via Trunk). Crate names retain
  the inherited `open-drive-*` spelling as a compatibility surface
  (see docs/decisions.md).
- SQLite via SQLx, 47 migrations (`migrations/0001`–`0047`),
  embedded in the binary; pre-migration backups are written
  automatically before pending migrations run on an existing DB.
- File bytes live in a content-addressed blob store on disk
  (BLAKE3), never in SQLite, never statically served; metadata in
  SQLite (WAL). Background jobs: durable table, retry with
  exponential backoff, dead-letter state, per-kind concurrency caps.
- Auth: argon2id passwords, server-side sessions (hashed tokens),
  short-lived API JWTs, scoped API keys (hashed, optional
  root-folder confinement), upload JWTs, CSRF double-submit for
  cookie callers, rate limits on auth/register/search/upload/social
  writes. Secure admin bootstrap (env token or CLI), never
  first-registrant auto-admin.
- CI: 11 GitHub Actions jobs (lockfile, fmt, clippy -D warnings,
  cargo test, release build, cargo audit/deny, Trunk frontend,
  Playwright e2e, SDK node/php/python).

## Product surface (implemented)
Drive (upload/organize/versions/trash/search/media/compression),
Private/Selected/Public sharing with centralized capabilities
(Read/Download/Comment/Broadcast/Debate/Share/Print all enforced),
anonymous Public read, libraries with governance and membership
workflow, walls/feed, composer, posts/comments/reactions,
profiles/follows/blocks, live sessions (external join URL),
debates, contributions/provenance, unified search/discovery,
16 notification kinds, reports/moderation/appeals with UI,
account export + deletion, relationship-map canvas on content
pages. Detail: docs/implementation/feature-status.md.

## Operations surface (Wave 3)
`KHETM_ENV` development/staging/production with fail-closed
production validation; `KHETM_*` env vars with legacy
`OPEN_DRIVE_*` accepted; structured JSON logging option;
`/healthz`, `/readyz`, token-gated `/metrics`; security/cache
headers; request timeout + access logs; backup/restore/smoke
scripts with a performed restore drill. No public production
deployment exists yet — artifacts and procedures are prepared,
deployment needs the owner's go-ahead. See docs/operations.md.

## Not built / unresolved
Internal live streaming and recording, private messaging,
participant rosters, folder follow/comments/activity — all
recorded as decisions in docs/decisions.md, not silently built.
