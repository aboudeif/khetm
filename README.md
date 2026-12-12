# Khetm

**Open-source Google Drive alternative in Rust — self-hosted, single binary.**

Khetm (from Ancient Egyptian *ḫtm* — seal, sealed storehouse or
fortress; Arabic ختم) is a file drive programmers can embed in their
own websites: upload, browse, organise and share files and folders,
with compression of files and images during upload, comments,
per-file activity history — plus a free desktop app to end file/photo
chaos on desktop. Khetm was formerly named Open Drive (renamed
2026-12-12, before any registry publication under the old name).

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
- **Deployment:** one binary (`khetm`), no mandatory database server,
  no paid service. Source: <https://github.com/aboudeif/khetm>.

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

See `docker-compose.yml` (service and image `khetm:0.2.0`). The
database and blobs live in a named volume; back them up with
Litestream (see `litestream.yml`). Existing installs: see the
compatibility note under [Configuration](#configuration).

## Integrate it in your app

Your backend can use Khetm as its file storage: create a scoped
API key in Settings, then upload (resumable, via tus), list, download,
search and create share links from Node, Python or PHP — about ten
lines to upload a file and get a public link. Browsers never see the
key; they upload with a short-lived token your server mints. Start
with the [integration guide](docs/integration.md), the runnable
examples ([Node](examples/node/README.md),
[Python](examples/python/README.md), [PHP](examples/php/README.md)),
and the SDKs in `sdks/` ([Node](sdks/node/README.md) — npm package
`khetm`; [Python](sdks/python/README.md) — PyPI package `khetm`,
import `khetm`; [PHP](sdks/php/README.md) — Composer package
`aboudeif/khetm`, published via the read-only mirror
<https://github.com/aboudeif/khetm-php-sdk>). The browser uploader
is `sdk/khetm-sdk.js`. The SDKs are installed from this repo for
now; registry publishing is prepared but not done yet, see
[PUBLISHING.md](PUBLISHING.md).

## Configuration

Everything is configured through environment variables prefixed with
`KHETM_` (see `crates/core/src/config.rs` — the single
authoritative config/defaults module). No secret or
environment-dependent value is hardcoded.

| Variable | Default | Meaning |
|---|---|---|
| `KHETM_HOST` | `127.0.0.1` | Bind address |
| `KHETM_PORT` | `3000` | HTTP port |
| `KHETM_PUBLIC_URL` | `http://127.0.0.1:3000` | Public base URL for share links (FR-O2) |
| `KHETM_LOG_LEVEL` | `info` | Tracing log filter |
| `KHETM_DATABASE_URL` | `sqlite://data/khetm.db` | SQLite database |
| `KHETM_BLOB_ROOT` | `data/blobs` | Content-addressed blob store |
| `KHETM_STAGING_DIR` | `data/staging` | In-progress tus upload staging |
| `KHETM_FRONTEND_DIST_DIR` | `crates/frontend/dist` | Built frontend to serve |
| `KHETM_SECRET_KEY` | *(ephemeral, generated)* | Token signing secret — **set this in production** |
| `KHETM_PAGE_SIZE_DEFAULT` | `100` | Default list page size (max 1000) |
| `KHETM_UPLOAD_JWT_LIFETIME_SECS` | `600` | Upload-JWT lifetime, 5–15 min (FR-E4) |
| `KHETM_SESSION_EXPIRY_SECS` | `2592000` | Web session expiry (30 days) |
| `KHETM_VERSION_RETENTION_COUNT` | `10` | Versions kept per file (D2) |
| `KHETM_ACTIVITY_RETENTION_DAYS` | `180` | Activity-log retention (D3) |
| `KHETM_JPEG_QUALITY_DEFAULT` | `85` | Balanced-preset JPEG quality |
| `KHETM_PNG_OPTIMIZATION_DEFAULT` | `2` | Balanced-preset PNG optimisation level |
| `KHETM_KEEP_ORIGINAL_DEFAULT` | `true` | Keep original alongside compressed copy (D8) |
| `KHETM_STRIP_METADATA_DEFAULT` | `true` | Strip metadata on re-encode |
| `KHETM_TUS_UPLOAD_EXPIRY_SECS` | `86400` | tus session expiry (24 h) |
| `KHETM_DB_BUSY_TIMEOUT_SECS` | `5` | SQLite busy timeout |
| `KHETM_DB_MAX_CONNECTIONS` | `5` | SQLite pool size |
| `KHETM_JOB_POLL_INTERVAL_SECS` | `5` | Background-job poll interval |
| `KHETM_JOB_CONCURRENCY_COMPRESS` | `2` | Max concurrent image encodes |
| `KHETM_SMALL_UPLOAD_MAX_BYTES` | `104857600` | Single-request upload cap (100 MiB) |
| `KHETM_SHARE_DEFAULT_EXPIRY_DAYS` | `30` | Default share-link expiry |

> **Compatibility note (rename).** The legacy `OPEN_DRIVE_*`
> environment variables are still accepted as a deprecated fallback
> (`KHETM_*` wins when both are set); an existing
> `data/open-drive.db` is picked up automatically when no database
> environment variable is set; and an existing Docker data volume
> can be reused by setting `KHETM_DATA_VOLUME=open-drive-data`
> (see `docker-compose.yml`).

## Layout

```
crates/core/        Shared core: config, errors, SQLite, blob store,
                    hashing, auth helpers, job queue, audit writer
crates/server/      `khetm` binary: axum server, /healthz, /api/v1 API
crates/frontend/    Leptos CSR web UI (English + Arabic, RTL)
migrations/         Numbered SQLite migrations (sqlx)
sdks/node/          Node.js/TypeScript SDK (server-to-server, API key)
sdks/python/        Python SDK (standard library only)
sdks/php/           PHP SDK (zero dependencies, ext-curl)
sdk/                Browser uploader widget (`khetm-sdk.js`, minted upload token)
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
