# Open Drive

**Open-source Google Drive alternative in Rust — self-hosted, single binary.**

Open Drive is a file drive programmers can embed in their own websites:
upload, browse, organise and share files and folders, with compression
of files and images during upload, comments, per-file activity history —
plus a free desktop app to end file/photo chaos on desktop.

> **Status: under development — v0.2.0, no release yet.** The app is
> functionally complete: files, images, music, videos and documents
> views, upload with compression, sharing (links and per-user
> grants), comments, filename + content search, dashboard, editable
> content classifications, notifications, trash, storage quota, and
> scoped API keys with Node/Python/PHP SDKs for embedding it in your
> own app. It is still pre-release software — expect rough edges,
> and keep backups of anything you store in it.

- **License:** Apache-2.0 (see `LICENSE`; the project is open-source).
- **Stack:** Rust (axum 0.8 + SQLite WAL + sqlx), Leptos (Rust/WASM) web UI.
- **Deployment:** one binary, no mandatory database server, no paid service.

## Quickstart

```sh
cargo run --release
# Server listens on http://127.0.0.1:3000
# /healthz -> {"status":"ok"}
```

Then open <http://127.0.0.1:3000>. The first run creates `data/` (SQLite
database, blob store, upload staging) automatically.

### Build the web UI

```sh
cargo install trunk --version 0.22.2 --locked
rustup target add wasm32-unknown-unknown
cd crates/frontend && trunk build
```

The server serves `crates/frontend/dist/` when it exists; until then it
serves a placeholder page and still answers the API.

### Docker

```sh
docker compose up --build
```

See `docker-compose.yml`. The database and blobs live in a named volume;
back them up with Litestream (see `litestream.yml`).

## Integrate it in your app

Your backend can use Open Drive as its file storage: create a scoped
API key in Settings, then upload (resumable, via tus), list, download,
search and create share links from Node, Python or PHP — about ten
lines to upload a file and get a public link. Browsers never see the
key; they upload with a short-lived token your server mints. Start
with the [integration guide](docs/integration.md), the runnable
examples ([Node](examples/node/README.md),
[Python](examples/python/README.md), [PHP](examples/php/README.md)),
and the SDKs in `sdks/` ([Node](sdks/node/README.md),
[Python](sdks/python/README.md), [PHP](sdks/php/README.md) —
installed from this repo for now; registry publishing is prepared
but not done yet, see [PUBLISHING.md](PUBLISHING.md)).

## Configuration

Everything is configured through environment variables prefixed with
`OPEN_DRIVE_` (see `crates/core/src/config.rs` — the single
authoritative config/defaults module). No secret or
environment-dependent value is hardcoded.

| Variable | Default | Meaning |
|---|---|---|
| `OPEN_DRIVE_HOST` | `127.0.0.1` | Bind address |
| `OPEN_DRIVE_PORT` | `3000` | HTTP port |
| `OPEN_DRIVE_PUBLIC_URL` | `http://127.0.0.1:3000` | Public base URL for share links (FR-O2) |
| `OPEN_DRIVE_LOG_LEVEL` | `info` | Tracing log filter |
| `OPEN_DRIVE_DATABASE_URL` | `sqlite://data/open-drive.db` | SQLite database |
| `OPEN_DRIVE_BLOB_ROOT` | `data/blobs` | Content-addressed blob store |
| `OPEN_DRIVE_STAGING_DIR` | `data/staging` | In-progress tus upload staging |
| `OPEN_DRIVE_FRONTEND_DIST_DIR` | `crates/frontend/dist` | Built frontend to serve |
| `OPEN_DRIVE_SECRET_KEY` | *(ephemeral, generated)* | Token signing secret — **set this in production** |
| `OPEN_DRIVE_PAGE_SIZE_DEFAULT` | `100` | Default list page size (max 1000) |
| `OPEN_DRIVE_UPLOAD_JWT_LIFETIME_SECS` | `600` | Upload-JWT lifetime, 5–15 min (FR-E4) |
| `OPEN_DRIVE_SESSION_EXPIRY_SECS` | `2592000` | Web session expiry (30 days) |
| `OPEN_DRIVE_VERSION_RETENTION_COUNT` | `10` | Versions kept per file (D2) |
| `OPEN_DRIVE_ACTIVITY_RETENTION_DAYS` | `180` | Activity-log retention (D3) |
| `OPEN_DRIVE_JPEG_QUALITY_DEFAULT` | `85` | Balanced-preset JPEG quality |
| `OPEN_DRIVE_PNG_OPTIMIZATION_DEFAULT` | `2` | Balanced-preset PNG optimisation level |
| `OPEN_DRIVE_KEEP_ORIGINAL_DEFAULT` | `true` | Keep original alongside compressed copy (D8) |
| `OPEN_DRIVE_STRIP_METADATA_DEFAULT` | `true` | Strip metadata on re-encode |
| `OPEN_DRIVE_TUS_UPLOAD_EXPIRY_SECS` | `86400` | tus session expiry (24 h) |
| `OPEN_DRIVE_DB_BUSY_TIMEOUT_SECS` | `5` | SQLite busy timeout |
| `OPEN_DRIVE_DB_MAX_CONNECTIONS` | `5` | SQLite pool size |
| `OPEN_DRIVE_JOB_POLL_INTERVAL_SECS` | `5` | Background-job poll interval |
| `OPEN_DRIVE_JOB_CONCURRENCY_COMPRESS` | `2` | Max concurrent image encodes |
| `OPEN_DRIVE_SMALL_UPLOAD_MAX_BYTES` | `104857600` | Single-request upload cap (100 MiB) |
| `OPEN_DRIVE_SHARE_DEFAULT_EXPIRY_DAYS` | `30` | Default share-link expiry |

## Layout

```
crates/core/        Shared core: config, errors, SQLite, blob store,
                    hashing, auth helpers, job queue, audit writer
crates/server/      `open-drive` binary: axum server, /healthz, /api/v1 API
crates/frontend/    Leptos CSR web UI (English + Arabic, RTL)
migrations/         Numbered SQLite migrations (sqlx)
sdks/node/          Node.js/TypeScript SDK (server-to-server, API key)
sdks/python/        Python SDK (standard library only)
sdks/php/           PHP SDK (zero dependencies, ext-curl)
sdk/                Browser uploader widget (minted upload token)
examples/           Runnable upload + share-link examples (node/python/php)
docs/               Integration guide (docs/integration.md)
tests/e2e/          Playwright end-to-end tests
```

## API

Base: `/api/v1`. JSON responses use a `{data, meta}` envelope (errors:
`{error: {code, message, details?, request_id}}`); cursor pagination
everywhere (`page_size` default 100, max 1000, opaque
`next_page_token`). Integrations authenticate with a scoped API key in
the `X-API-Key` header (`files:read`, `files:write`, `shares:create`,
`uploads:create` — enforced on every route; keys are forbidden on the
account surface). Uploads are resumable via tus
(`POST/PATCH/HEAD /api/v1/uploads`), with a multipart small-upload path
at `POST /api/v1/files`. See the
[integration guide](docs/integration.md) for SDKs, browser embedding
and raw-API notes, and `API-COVERAGE.md` for the full endpoint
inventory.

## Contributing

See `CONTRIBUTING.md`. In short: run `cargo fmt`, `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo test --workspace`,
and read the Technical Requirements §6 compliance rules before writing
code — no magic numbers, no hardcoded user-facing strings, no hardcoded
hosts/paths/secrets, one central config module, data separate from code.

## Licence

Apache-2.0. See `LICENSE`.
