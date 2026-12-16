# Khetm 𓋩𓅓𓉐

Khetm is an open-source social network built around shared digital
libraries and digital content: people publish files and media,
organize them into community libraries, post and discuss around
them, run live sessions and debates, and contribute sources,
corrections and translations — with sharing and permissions under
the owner's control.

**Name:** Khetm comes from Ancient Egyptian **ḫtm** (𓋩𓅓𓉐),
meaning a tightly sealed box, a vault, or a sealed storehouse.

> **Status:** functional social network (version 0.2.0), not yet
> deployed to a public production instance by the project. The
> feature list below describes what is implemented today; known
> limitations are listed honestly at the end.

## What exists today

- **Files & content** — upload (resumable tus + multipart), folders,
  versions, trash, favorites, media views (images/music/video),
  previews and thumbnails, full-text search over names and extracted
  content, compression reports, per-file comments and activity.
- **Sharing & permissions** — Private / Selected / Public sharing
  modes; a centralized permission engine (Allow overrides Deny,
  No Rule is not Deny, Blocked is the highest restriction);
  independent Read / Download / Comment / Broadcast / Debate /
  Share / Print capabilities, all enforced server-side; anonymous
  read-only access to Public content; link shares and direct grants.
- **Libraries** — community spaces that reference (never own) files:
  sections, membership policies (open / approval / invitation),
  owner + Responsible governance, library walls, cover images,
  ownership transfer. Membership is a dynamic access group.
- **Social layer** — Discover/Following walls with category filters,
  post composer with attachments and drafts, posts/comments/
  reactions, profiles, independent Follow for users/libraries/files
  (following never grants read access), blocking, unified search
  and discovery, 16 kinds of notifications with access-aware links.
- **Live sessions & debates** — schedule/start/end live sessions
  around content with in-session messages and an external HTTPS
  join URL (no internal streaming or recording — see limitations);
  debates with optional sides, arguments and reactions.
- **Contributions & provenance** — sources, corrections,
  translations, versions and notes, with original-author attribution
  and rights declarations (a declaration is a claim, not legal proof).
- **Trust & safety** — reporting for 12 target kinds, structured
  copyright-complaint intake, admin moderation queue with
  restrict/remove/restore/suspend, appeals, and an audit trail.
  See [docs/moderation-copyright.md](docs/moderation-copyright.md).
- **Privacy** — account data export (JSON) and password-confirmed
  account deletion from Settings → Security. See
  [docs/privacy.md](docs/privacy.md).
- **Platform** — Rust (Axum) + SQLite backend, Leptos/WASM frontend,
  9 locales with Arabic/English RTL/LTR, scoped API keys (with
  optional root-folder confinement), background jobs with retry and
  dead-letter handling, health/readiness/metrics endpoints,
  structured logging, backup/restore/smoke-test scripts.

## Known limitations

- Live sessions use an external join URL; there is no internal
  video streaming or recording (unresolved product decision).
- No private messaging (unresolved product decision).
- No participant roster endpoint for live sessions/debates yet.
- Non-English/Arabic locales carry English text for newer strings
  pending native-speaker review; key parity is CI-gated.
- Windows packages are unsigned (see
  [docs/operations.md](docs/operations.md#windows-release-signing)).
- SDKs under `sdk/` and `sdks/` are inherited from Open Drive,
  still carry Open Drive naming, and their direction within Khetm
  is undecided. Internal crate/binary/env names also retain some
  Open Drive spellings as documented compatibility surfaces
  (`OPEN_DRIVE_*` env vars still work; `KHETM_*` wins when both
  are set).

## Origin

Khetm is forked from [Open Drive](https://github.com/aboudeif/open-drive),
an open-source, self-hosted file drive released under the Apache
License 2.0. Khetm is an independent project with its own direction;
it is not a release of Open Drive, and Open Drive continues as its
own project. Improvements can flow one way, Open Drive → Khetm
(Apache-2.0 code can be incorporated into an AGPL-3.0 project);
Khetm contributions do not flow back unless separately licensed.
Portions originally from Open Drive remain under Apache-2.0; see
[`NOTICE`](NOTICE).

## Getting started

Requirements: Rust (see `rust-toolchain.toml`), Trunk 0.22.2 for
the frontend, Node 22+ only for the Playwright e2e suite.

```sh
# Backend (API on http://127.0.0.1:3000)
cargo run -p open-drive

# Frontend (in another terminal; output served by the backend)
cd crates/frontend && trunk build
```

Or with Docker (app + data volume; put Caddy in front for TLS —
see `Caddyfile.example`):

```sh
docker compose up --build
```

The first administrator is provisioned explicitly — the first
registrant is never silently made admin. Set `KHETM_ADMIN_EMAIL`
and `KHETM_ADMIN_BOOTSTRAP_TOKEN` (at least 32 characters) before
first registration and present the token when registering that
email, or run the server once with `--bootstrap-admin <email>` to
promote an existing account. Remove the bootstrap variables after
provisioning.

For staging/production configuration (environments, secrets, TLS,
backups, monitoring, rollback), see
[docs/operations.md](docs/operations.md). In production mode
(`KHETM_ENV=production`) the server refuses to start without a
real `KHETM_SECRET_KEY` (≥32 characters) and an `https://`
`KHETM_PUBLIC_URL`.

## Documentation

- [Current state](docs/architecture/current-state.md) ·
  [Feature status](docs/implementation/feature-status.md) ·
  [Permissions](docs/architecture/permissions.md)
- [API contracts & limitations](docs/api.md) ·
  [Design system & UX patterns](docs/design-system.md)
- [Operations](docs/operations.md) ·
  [Privacy](docs/privacy.md) ·
  [Moderation & copyright](docs/moderation-copyright.md) ·
  [Security review](docs/security-review.md) ·
  [Performance](docs/performance.md) ·
  [Unresolved decisions](docs/decisions.md)

## Contributing

Contributions are welcome, but please read
[`CONTRIBUTING.md`](CONTRIBUTING.md) first. In particular, Khetm
requires agreement to its Contributor License Agreement
([`CLA.md`](CLA.md)) before a contribution can be merged.

## License

Khetm as a whole is licensed under the
[GNU Affero General Public License v3.0](https://www.gnu.org/licenses/agpl-3.0.html)
(AGPL-3.0). See the `LICENSE` file in this repository for the full
license text. Portions originally from Open Drive remain under the
Apache License 2.0; see [`NOTICE`](NOTICE). Nothing in this project
claims that the original Apache-2.0 code has been relicensed.
Contributors retain copyright in their contributions and agree to
the terms in [`CLA.md`](CLA.md).
