# Khetm operations — environments, deployment, backup, monitoring, rollback

No public production deployment exists yet. This document prepares
the artifacts and procedures; deploying externally requires the
owner's explicit go-ahead.

## Environments
| | development | staging | production |
|---|---|---|---|
| `KHETM_ENV` | `development` (default) | `staging` | `production` |
| Secret | ephemeral allowed (warning) | set a real one | **required**, ≥32 chars, startup fails otherwise |
| Public URL | http://127.0.0.1:3000 | https staging domain | **https required**, startup fails otherwise |
| Logs | text | json recommended | json |
| Data | local `data/` | own volume/DB | own volume/DB, backups on |
| Metrics | off unless token set | token set | token set, scraped privately |

Staging must never share a database, blob store, secret or metrics
token with production. Migrations run automatically at startup
(embedded); a pre-migration backup is written next to the DB
before pending migrations apply to an existing database.

## Configuration
All settings are environment variables. `KHETM_*` is the current
spelling; legacy `OPEN_DRIVE_*` is accepted for every setting and
`KHETM_*` wins when both are set. Invalid values fail startup with
a stable error key (values are never echoed). Key settings:
`KHETM_ENV`, `KHETM_HOST`, `KHETM_PORT`, `KHETM_PUBLIC_URL`,
`KHETM_SECRET_KEY`, `KHETM_DATABASE_URL` (`sqlite://…`),
`KHETM_BLOB_ROOT`, `KHETM_STAGING_DIR`, `KHETM_FRONTEND_DIST_DIR`,
`KHETM_LOG_LEVEL`, `KHETM_LOG_FORMAT` (`text`|`json`),
`KHETM_METRICS_TOKEN` (≥32 chars; unset disables `/metrics`),
`KHETM_ADMIN_EMAIL` + `KHETM_ADMIN_BOOTSTRAP_TOKEN` (first-admin
provisioning only; remove after use). Defaults and every limit
live in `crates/core/src/config.rs` — that file is the reference.
Secrets come from the environment/secret manager only: never
commit them, never log them (config `Debug` output is redacted).

## Deployment procedure
1. Build: `cargo build --release` + `trunk build` in
   `crates/frontend`, or `docker compose up --build`.
2. Back up first (`scripts/backup.sh`) when upgrading an existing
   instance; note the current version/commit for rollback.
3. Set production env (above), start behind the TLS proxy,
   watch startup logs for migration + `khetm listening`.
4. Run `scripts/smoke-test.sh` with `BASE_URL` (and a smoke
   account) — all checks must pass before announcing.
5. Verify `/metrics` scraping and alert rules (below) are live.

## TLS
Terminate TLS at a reverse proxy; the app binds loopback/container
port and trusts `KHETM_PUBLIC_URL` for links. `Caddyfile.example`
is a working Caddy setup (automatic HTTPS). The app sends HSTS
when the public URL is https. Never expose the app port directly
to the internet in production.

## Health, logs, metrics, alerts
- `GET /healthz` — liveness + version + environment.
- `GET /readyz` — DB reachable and data dirs present (503 else).
- `GET /metrics` — Prometheus text; 404 unless
  `KHETM_METRICS_TOKEN` is set, then Bearer-token required.
  Series: `khetm_uptime_seconds`, `khetm_http_requests_total`,
  `khetm_http_errors_total`, `khetm_users`, `khetm_files`,
  `khetm_libraries`, `khetm_posts`, `khetm_jobs{status}`.
- Logs: structured JSON with `KHETM_LOG_FORMAT=json`; access logs
  carry method, path (no query string), status, duration.
  Error tracking hook: ship JSON logs to your aggregator and
  alert on `level=ERROR`; there is no built-in Sentry client —
  adding one is a deliberate dependency decision.
- Suggested alerts: `/readyz` failing 2 min; 5xx rate >1% over
  10 min; `khetm_jobs{status="dead"}` increasing; disk usage of
  the data volume >80%; backup job failure / no backup in 26 h;
  TLS certificate expiry <14 days (proxy-level).

## Backup & restore
- `scripts/backup.sh` — online SQLite snapshot + blob copy +
  SHA-256 manifest. Schedule daily (cron/systemd timer) and copy
  backups off-host; a backup on the same disk is not a backup.
  `litestream.yml` remains available for continuous WAL
  replication to S3-compatible storage (blobs still need their
  own sync).
- `scripts/restore.sh <backup-dir> [target-dir]` — verifies the
  manifest, restores DB + blobs. **Stop the server first.**
- Restore drill (performed 2026-12-16, local): seeded a staging
  instance (registered user, published post), backed up while
  running, stopped the server, deleted the data directory,
  restored from the backup (manifest verified), restarted, and
  `scripts/smoke-test.sh` passed all checks including login; the
  pre-backup post was present in the Discover feed. Repeat this
  drill on staging before any production launch and quarterly.

## Rollback
1. Stop the new version. 2. Restore the pre-upgrade backup if
   migrations ran (schema changes are forward-only; never run an
   old binary against a newer schema). 3. Start the previous
   binary/image with the same env. 4. Smoke test. Data written
   after the backup is lost — that is why step 2 of deployment
   (backup first) is not optional.

## Incident response
1. Confirm scope via `/readyz`, metrics, JSON logs (request ids
   correlate API errors to log lines). 2. If data exposure is
   suspected: rotate `KHETM_SECRET_KEY` (invalidates sessions/
   JWTs), revoke API keys, preserve logs + a backup snapshot for
   analysis before changing anything else. 3. Communicate status
   honestly; do not claim resolution before smoke tests pass.
4. Post-incident: record timeline, root cause, and the fix in
   the changelog; add a regression test where applicable.

## Windows release signing
Current state: the Windows x64 package (`.github/workflows/
release.yml`) is **unsigned**. Users will see SmartScreen
"unknown publisher" warnings; the package README says so plainly.
Options, in order of cost: (1) keep unsigned + publish SHA-256
checksums (current); (2) SignPath Foundation free signing for
open-source projects (application + CI integration, used by the
sibling PDF Toolbox project — pending there too); (3) a commercial
OV/EV code-signing certificate (annual cost, identity vetting;
EV also removes SmartScreen reputation delay). No signing
identity exists yet; choosing one is an owner decision with a
real-world identity/cost component, so it is documented here
rather than silently assumed.
