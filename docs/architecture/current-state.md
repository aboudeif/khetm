# Khetm — Current State (audit, 2026-12-14)

## Foundation
- Rust workspace: `crates/core`, `crates/server`, `crates/frontend`.
- Backend: Axum. Frontend: Leptos (WASM, Trunk). Database: SQLite via SQLx
  (34 migrations, `migrations/0001`–`0034`).
- Auth: argon2 password hashing, JWT, server-side auth sessions, API keys.
- Background jobs table with backoff/dead-letter; notifications with
  preferences; FTS search over files incl. stored extracted content.
- CI on GitHub Actions; main baseline green (run 49035962236, d04e4f0).

## Inherited from Open Drive (present today)
File/folder/blob storage with per-user dedup, versions, trash, favorites,
playlists, classifications, media metadata + views (images/music/video),
compression reports, tus resumable uploads, shares, grants, comments,
activity events, notifications, search, SDKs and integration examples.

## Not built yet (Khetm social layer)
Libraries and sections, library membership/governance, follow graph
(users/libraries/files), posts/reactions, unified activity feed and walls,
live sessions, debates, contributions, unified cross-entity search,
moderation/trust workflows.

## Sharing today
Inherited `shares` and `grants` tables/services exist. The target model
(Private / Selected / Public, centralized permission engine,
Allow/Deny/No Rule with Allow-Overrides-Deny, independent Read/Download
capabilities, dynamic library-membership grants) is Stage 1 work and must
be verified against the inherited implementation before extension.
