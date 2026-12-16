# Performance & reliability (Wave 3, §2.21)

## Bundle / route loading
The frontend is a single Leptos CSR WASM bundle (Trunk). There is
no per-route code splitting today: first load pays for the whole
app, subsequent navigation is instant and cache-friendly
(fingerprinted assets are served immutable for a year; HTML is
no-cache). Trade-off accepted for now: splitting a Leptos CSR app
by route needs lazy component loading that the framework does not
make trivial, and build times are already long. Mitigations in
place: release profile tuned for the frontend crate, gzip/zstd at
the proxy (Caddy example), immutable caching, lazy grid
thumbnails (`loading="lazy"`, fixed dimensions to avoid layout
shift). Revisit if first-load metrics on real devices demand it.

## Core Web Vitals — measurement notes
No field data exists (no production deployment), so no CWV
numbers are claimed. How to measure once deployed: Lighthouse /
WebPageTest on `/` (Discover), a library page and a content page,
mobile profile, Arabic + English; watch LCP (WASM download +
first feed render), CLS (thumbnail dimensions are fixed; avatar
fallbacks are initials), INP (composer publish, feed load-more).
Record results here with date, commit and device profile before
drawing conclusions.

## Backend
- Cursor pagination everywhere collections grow (Wave 3 closed
  library content/sections/responsibilities/join-requests/
  invitations/blocks); keyset indexes in migration 0047.
- Library content: section filter in SQL + one joined batch query
  for node metadata (was per-reference queries + in-memory
  filtering that underfilled pages). Per-node permission checks
  remain authoritative.
- Indexes already cover feed, search FTS, notifications,
  libraries, posts, live/debates/contributions, jobs claim.
- Jobs: retry with exponential backoff (30 s base, ×2, 30 min
  cap), dead-letter after max attempts, per-kind concurrency,
  10 min default timeout. Uploads: tus resume + idempotent
  creation; multipart capped; quota checked before promotion.
- Timeouts: JSON API 60 s (streaming exempt); DB busy timeout;
  graceful shutdown drains in-flight requests.
- Rate limits: docs/api.md. Graceful failure: error envelope with
  stable codes, retry states in UI, jobs dead-letter instead of
  vanishing, pre-migration backups, restore drill performed.

## Known costs
- Release/Trunk builds are slow (large Leptos view types);
  CI build/frontend jobs take ~2 h. This is a developer-velocity
  cost, not a runtime one.
- SQLite single-writer: right-sized for self-hosted scale;
  horizontal scaling would need a different store (decision, not
  a bug).
