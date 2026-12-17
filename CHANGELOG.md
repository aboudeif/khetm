# Changelog

All notable changes to Khetm are documented here. Entries before the Khetm foundation fork are inherited Open Drive history. The format is
based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Fixed

- Final consolidated review/testing (§3, version 0.3.0): stored
  XSS in header search snippets (untrusted file name/content was
  rendered via `inner_html` unescaped; now escaped with only the
  server `<mark>` highlights restored — docs/security-review.md
  S-8); moderation queue offered actions the backend rejects for
  the target kind (now mirrors the backend action matrix);
  library join could 500 with `SQLITE_BUSY_SNAPSHOT` under
  parallel page loads (join now uses `BEGIN IMMEDIATE` write
  transactions); anonymous Discover panicked the WASM app
  (composer mounted before the session probe resolved, then
  its async completion touched disposed signals — composer now
  mounts only for a resolved signed-in session and the picker
  async path is disposal-safe; e2e regressions in
  `tests/e2e/final.spec.ts`); Cargo manifest warnings resolved (redundant
  homepage, unused workspace dependency); `.row-actions`
  hover-reveal opacity was scoped to all surfaces, making the
  composer Publish button, moderation actions and other
  primary actions invisible on hover-capable desktops (now
  scoped to file tiles/list rows only); missing
  `post.attach_own`/`post.attach_public` locale keys added to
  all nine locales (raw keys rendered in the attachment
  picker); anonymous mobile header no longer overlaps
  (Create-account hidden at phone widths, still in the welcome
  prompt). Version bumped
  0.2.0 → 0.3.0 for the production-ready checklist completion;
  no production deployment or release publication is implied —
  that remains the owner's go-ahead.

### Added

- Ops/security/performance/docs (production-ready Wave 3):
  cursor pagination completed (library content/sections/
  responsibilities, join requests, invitations, blocks);
  Idempotency-Key replay protection on post creation; account
  data export and password-confirmed deletion (anonymization)
  with Settings UI; `KHETM_ENV` environments with fail-closed
  production validation and `KHETM_*` env aliases; structured
  JSON logging, access logs, request timeout, security/cache
  headers, stored-XSS guard for HTML/SVG/JS uploads, token-gated
  Prometheus `/metrics`; backup/restore/smoke-test scripts with a
  performed restore drill; README and operations/privacy/
  moderation-copyright/security/performance/API/design docs
  rewritten to actual state; API-key confinement and per-kind
  notification recipient tests.
- Backend core (production-ready Wave 1): secure admin bootstrap
  (`KHETM_ADMIN_EMAIL` + `KHETM_ADMIN_BOOTSTRAP_TOKEN`, or
  `--bootstrap-admin <email>` CLI; first registrant is never silently
  admin); centralized enforcement of Comment/Broadcast/Debate/Share/
  Print capabilities (Allow overrides Deny, No Rule is not Deny,
  Blocked highest, Follow never grants Read) including a print
  endpoint; anonymous read-only access to Public content with Download
  and Print as separate capabilities; authorization-aware
  `GET /nodes/{kind}/{id}/libraries`; enriched social/attachment/
  library/node/search DTOs (avatars, covers, follower counts,
  attachment metadata, PDF page count); cursor pagination for
  libraries, members, posts, comments, live sessions/messages,
  debates/arguments, contributions and social lists; social
  notifications (follow, comment, reaction, library invite/membership,
  live, debate, contribution, moderation outcome/appeal) with
  access-aware navigation; related posts including
  attachment-associated posts; attachable-file discovery (own + Public)
  consumed by the composers; tri-state PATCH semantics (explicit null
  clears optional fields); moderation completion (expanded report
  targets, structured copyright intake, appeals, audit-trail listing);
  API-key root-folder confinement on general routes. Live/debate lists
  now order by creation time for stable pagination. Contracts:
  `docs/architecture/backend-core-wave1.md`. No version bump.

### Changed

- Khetm foundation fork (2026-12-12): Khetm (Ancient Egyptian ḫtm,
  seal/sealed storehouse) starts as an independent
  open-source project forked from Open Drive, aiming to become a
  social network for sharing media/files and collaborating on them.
  Khetm as a whole is licensed AGPL-3.0 with a Contributor License
  Agreement (see `CLA.md`); portions originally from Open Drive remain
  under Apache-2.0 (see `NOTICE`). Product/UI branding renamed to
  Khetm; inherited SDKs/examples and internal env/binary/crate names
  are pending Khetm direction. Social features are not built yet.
  No app version bump (stays 0.2.0).

### Added

- SDK publishing preparation + SDK CI coverage (2026-12-12, Abdullah
  approved both): the Node/Python/PHP SDKs are renamed to their
  registry names (`open-drive` on npm, `open-drive` on PyPI,
  `aboudeif/open-drive` on Packagist — availability verified, nothing
  published yet) and versioned independently of the server, starting
  at 0.1.0. Package metadata completed for all three registries
  (npm `files` whitelist + `publishConfig`, PyPI classifiers/URLs/
  LICENSE/MANIFEST.in, Composer support URLs); `PUBLISHING.md` is the
  per-registry release runbook, including the finding that Packagist
  cannot publish `sdks/php` from this monorepo and needs a
  subtree-split mirror repo. CI gains `sdk-node`, `sdk-php` (with
  `composer validate --strict`) and `sdk-python` jobs running the SDK
  suites on every push. No app version bump (stays 0.2.0).

## [0.2.0] - 2026-12-09

### Added

- Phase 2 Batch C (2026-12-10): job improvements. Failed jobs retry
  with exponential backoff (30 s, then 60 s, capped at 30 min) instead
  of immediately, and a job that exhausts its 3 attempts moves to the
  dead-letter state `dead` (never claimed again) with the stable
  failure message key stored as `last_error`. New owner-scoped
  endpoints `GET /api/v1/jobs/{id}` and `GET /api/v1/jobs`
  (`?status=` filter, cursor-paginated); another user's job — or an
  owner-less system job — answers `NotFound`. No version bump (stays
  0.2.0).

- Phase 2 Batch A (2026-12-10): media extraction core. Video
  metadata (duration, dimensions, codec) from a hand-rolled pure-Rust
  ISOBMFF + Matroska/WebM parser — no ffprobe, no new dependency
  (decision D-07). Embedded audio cover art is served as thumbnails
  through the existing thumbnail endpoint. EXIF orientation (1–8) and
  camera (`Make Model`) are now persisted, GPS coordinates are stored
  per FR-D6 (owner/admin DTOs only, never in share previews), and
  audio tags/duration are re-extracted from the full file at finalize
  so end-of-file tags (e.g. ID3v1) are no longer missed. New `FileDto`
  fields: `orientation`, `camera`, `codec`, `has_artwork`,
  `gps_latitude`, `gps_longitude`. No version bump (stays 0.2.0).

- UI feedback round: grid files view with folder icons and thumbnails,
  hover-reveal file controls, floating collapsible uploads list with real
  progress, Videos view, search as a tool on every files page and home,
  7 new locales, settings gear menu, activity format (day, time, file
  name once, activity, username), iPhone-standard polish, new logo and
  app icon.

### Fixed

- Phase 2 Batch C (2026-12-10): the hourly `prune_thumbnails` job
  could never be enqueued — migration 0012 constrained the `jobs.kind`
  CHECK to six values and `prune_thumbnails` was not among them, so
  every hourly enqueue failed with a CHECK violation (logged by the
  maintenance loop) and the orphan-thumbnail sweep never ran as a job.
  Migration 0025 widens the CHECK to all seven kinds; a regression
  test enqueues and claims a `prune_thumbnails` job.

- Phase 5 §6 audit fixes V1–V3: cursor overfetch now uses the single
  `PAGE_OVERFETCH_ROWS` constant everywhere (no bare `+ 1`, no local
  duplicate); upload progress uses the named `PERCENT_SCALE` constant;
  fallback content type defined once and shared between the files and
  shares routes.

### Changed

- Phase 1 Batch 5 (2026-12-10): the frontend, JS SDK and e2e suite now
  call `/api/v1` only — no client code calls `/v1` anymore (the `/v1`
  backend routes are untouched; their deletion is the next batch).
  Responses are unwrapped from the `{data, meta}` envelope, errors
  are read as `{error: {code, message, details, request_id}}` and the
  request id is shown with errors. Renamed resources adopted (`/nodes`,
  `POST /folders`, `/me`, `/trash`, `/files/{id}/download`,
  `POST /nodes/{id}/move`, `GET /nodes/{id}/path`,
  `GET /api/v1/activity/{id}`, `GET /api/v1/shares`), server sort on
  the file list, and typed settings (`GET/PATCH /api/v1/settings`,
  `GET/PUT /api/v1/settings/compression`, used-only storage usage).
  On login and app startup the server locale/theme (from `/me`)
  overwrite the localStorage fallback; the legacy profile returned by
  the auth endpoints is never read for settings. One minimal backend
  fix: the envelope now also unwraps comment pages (`threads`).

- Phase 1 Batch 6 (2026-12-10): the legacy `/v1` mount is deleted
  (atomic cutover, no alias). The live API is `/api/v1` only; any
  former `/v1…` path answers 404 with the standard error body,
  never the SPA fallback. The legacy profile endpoints
  (`/users/me`, `/users/me/quota`) and the dispatching
  `POST /v1/files` (multipart-or-folder) are gone with it; folder
  creation is `POST /api/v1/folders` and the profile is the typed
  `GET/PATCH /api/v1/me`. Tus creation `Location` is always
  `/api/v1/uploads/{id}`. The `/v1` backend test suites are deleted;
  the `/api/v1` suites cover the cutover including a negative test
  asserting 404 for former `/v1` paths.

## [0.1.0] - Unreleased

### Added

- Foundation (Stream 1): Cargo workspace (`open-drive-core` library,
  `open-drive` server binary, Leptos CSR frontend skeleton), Rust
  1.100.1 toolchain pin, edition 2024.
- Single authoritative config/defaults module (`crates/core/src/config.rs`,
  NFR-C4) with every limit, timeout and size as a named, documented
  constant; environment variables prefixed `OPEN_DRIVE_`.
- Machine-readable `AppError` codes mapped to HTTP statuses, returned as
  `{"code": ..., "message": ...}`.
- SQLite (WAL mode, `busy_timeout`, `foreign_keys = ON`) with embedded
  sqlx migrations for all MVP tables (users, folders, blobs, files,
  versions, comments, activity events, FTS5, shares, API keys, uploads,
  jobs); append-only trigger on `activity_events`.
- Content-addressed local-filesystem blob store behind a narrow
  `BlobStore` trait (streaming put/get, atomic promotion).
- BLAKE3 hashing helpers + SHA-256 interoperability column helper.
- argon2id password hashing/verification (OWASP parameters).
- Durable in-process job queue (`jobs` table, claim/complete/fail,
  `spawn_blocking` for CPU-heavy work).
- Single audit writer `audit::record` (same-transaction writes, event
  catalogue as a data file).
- axum 0.8 server with `/healthz`, `/v1` scope placeholder, `ServeDir`
  static frontend serving with `index.html` fallback, graceful shutdown.
- Leptos 0.8.23 CSR frontend skeleton with English + Arabic locale files.
- CI (GitHub Actions): fmt, clippy (`-D warnings`), tests, release
  build, cargo-audit (report-only) + cargo-deny (licences/bans),
  frontend trunk build, Playwright e2e smoke test, Cargo.lock
  generation job.
- Docker multi-stage build, `docker-compose.yml`, `litestream.yml`,
  `Caddyfile.example`.
