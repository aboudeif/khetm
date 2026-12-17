# Khetm — Feature Status vs Plan (2026-12-16, after Wave 3)

| Capability | Status |
|---|---|
| File/folder upload, organize, versions, trash | Inherited, present |
| File sharing (link shares/grants) | Present, evaluated through the permission engine |
| Private / Selected / Public modes | Stage 1, implemented |
| Centralized permission engine (Allow/Deny/No Rule) | Stage 1, implemented |
| Read vs Download capabilities | Stage 1, implemented |
| Libraries, sections, owner/responsible, membership | Stage 2, implemented; gap closure added approval join-requests, invitations (accept/decline), ownership transfer, cover upload/display, and the members-only visibility fix on join |
| Follow users / libraries / files | Stage 2, implemented |
| Posts, comments, reactions | Stage 2, implemented (comments inherited on files) |
| Unified activity + walls (personal/library/discover/following) | Stage 3, implemented (activity events inherited) |
| Unified cross-entity search + discovery | Stage 3, implemented (file FTS inherited) |
| Live sessions around files/folders/libraries | Stage 4, implemented: schedule/start/end/cancel, host + participants, in-session messages, feed/search/discovery integration. No built-in media transport or recording; external HTTPS join URL seam only (decision #9 open) |
| Debates around content | Stage 4, implemented: optional sides, participants, one-level argument replies, reactions, feed/search/discovery integration |
| Contributions + provenance | Stage 4, implemented: contribution records, author/original-author/source attribution, optional attachment/version link, feed/search integration, library contributions view |
| Distribution-rights declarations | Stage 4, implemented: owner/author/authorized-distributor/unknown basis, original author, license note; gap closure added share-dialog + file-details attribution UI and an upload-flow basis picker |
| Reports + moderation queue/actions | Stage 4, implemented: report targets, admin queue, restrict/unrestrict/remove/restore wired into blocked/soft-delete state. Gap closure added account suspension (admin suspend/unsuspend: login/API authentication rejected, sessions revoked, content/profile hidden from others and preserved, restore on unsuspend). Wave 2 added the moderation UI: report submission for all 12 targets with structured copyright intake, admin queue (reports/appeals/audit), suspend/unsuspend, my reports, appeals. Moderation/copyright procedure remains a policy decision (#10) |
| User blocking | Stage 4, implemented: mutual content invisibility through permission evaluation, follow/comment/feed/discovery guards |
| Notifications | Wave 2: `/notifications` page for all 16 kinds, read/unread, mark-all-read, revoked-access-safe navigation, preferences link (see `ui-wave2.md`) |
| Post composer + walls UI | Gap closure: composer on Home (standalone + attachment) and library walls (associated posts); personal wall on profiles, library wall on library pages; followers/following pages; `/` lands on the Home feed for authenticated users (file browser at `/files`, "My Files" nav). Phase UI-2: content-primary feed cards with reactions, inline + `/posts/:id` post comments, report form, searchable multi-attachment composer, localized relative timestamps (see `ui-2-feed.md`) |
| HTTP route-level authorization tests | Gap closure: `crates/server/tests/authorization_api.rs` drives the production router for private-file invisibility, Read-without-Download, blocked content, suspension hide/restore, membership approval, and the members-only join fix |
| Libraries + profiles UI | Phase UI-3: discovery search/filter, Library Home hierarchy with section navigation and content browser, add-content picker, separated management area (sections, responsibilities, requests/invitations, members, settings/cover/transfer/delete), rich profile header with avatar, bio/website editing, block/unblock (see `ui-3-libraries.md`) |
| Content page UI | Phase UI-4: `/content/:id` connects preview/details with the social layer — owner/attribution + rights display, sharing mode and server-reported capabilities, follow file, related posts + composer entry point, contributions, live/debate summaries + create entry points, file comments and activity; attachment/node/search navigation opens the content page. Reader capabilities on node DTOs now come from the permission engine instead of owner flags (see `ui-4-content.md`) |
| Live / debates / contributions / search UI | Phase UI-5: `/live` + `/live/:id` (status filters, create/edit/start/end/cancel/delete, join/leave, session messages, external join URL labelled external — no in-platform streaming), `/debates` + `/debates/:id` (sides, join/leave, arguments + replies + reactions, close/reopen), `/contributions` + `/contributions/:id` (kind filters, shared create/edit form, provenance, node rights display/edit per owner/admin), unified search typed navigation for every returned kind, discovery rail detail/see-all links (see `ui-5-live-debates-search.md`) |
| Arabic/English + RTL/LTR | All 9 locales (en, ar, fr, es, de, pt, tr, ru, hi) at full effective parity: zero missing/extra, placeholder sets identical, enforced by a unit test in CI. Wave 2 added 159 keys (English/Arabic translated; other locales carry English text pending native review). Arabic RTL / English LTR asserted on all main surfaces (see `ui-6-qa.md`, `ui-wave2.md`) |
| Frontend UI remediation (UI-0..UI-6) | Complete (PRs #26–#32): shell + mobile bottom nav/drawer, social feed, Library Home + profiles, content page, live/debates/contributions/search pages, QA pass with responsive/RTL/a11y assertions (79 Playwright tests). Windows release v0.2.0 cut from this state |

## Known limitations

- Live media transport (WebRTC/HLS), recording, and provider integration are not implemented; sessions expose a provider-agnostic external join URL only.
- Anyone who can read the associated content may start a live session or debate around it, including Selected content they can access; visibility follows the content (decision #3 default, open to revisit).
- Moderation mechanisms and UI exist (including account suspension, copyright intake and appeals); procedure is documented in docs/moderation-copyright.md, but there is no automatic repeat-infringement policy — that remains an owner decision, not an invented auto-policy.
- The post composer's attachment picker uses the attachable-files endpoint (own + public) with cursor load-more and upload-new (Wave 2).
- Non-English/Arabic translation quality has not had native-speaker review (key/placeholder parity is complete and CI-gated since UI-6).
- Wave 1 enriched the social DTOs and added cursor pagination; Wave 2 consumes them across feed, search, content, libraries, profiles, live, debates, contributions, notifications and moderation. Library management member pickers still load the first members page for select lists.

## Wave 3 additions (ops / security / performance / docs)

| Capability | Status |
|---|---|
| Cursor pagination | Complete for growing collections, including library content, sections, responsibilities, join requests, invitations and blocks (Wave 3). Section order is `(position, id)`; reordering mid-pagination may repeat/skip a section |
| Idempotency | `Idempotency-Key` replay protection on post creation (claim protocol, 7-day retention); tus upload creation already idempotent; reactions/follows are naturally idempotent |
| Account export / deletion | Implemented: `GET /me/export` (JSON, capped sections flagged when truncated), `DELETE /me` password-confirmed anonymization; Settings → Security UI. See docs/privacy.md |
| Environments / config validation | `KHETM_ENV` development/staging/production; production fails closed without a ≥32-char secret and https public URL; `KHETM_*` aliases for every setting |
| Observability | JSON log option, access logs without query strings, `/healthz` + `/readyz`, token-gated Prometheus `/metrics` (disabled unless `KHETM_METRICS_TOKEN` set) |
| Security headers / cache | CSP, nosniff, referrer/permissions policy, HSTS on https, API no-store, immutable fingerprinted assets; HTML/SVG/JS uploads never render inline |
| Backup / restore / smoke | `scripts/backup.sh`, `scripts/restore.sh`, `scripts/smoke-test.sh`; restore drill performed locally with evidence (docs/operations.md) |
| Performance | Library-content N+1 removed (joined batch + SQL section filter), pagination indexes (migration 0047), request timeout for JSON API, lazy grid thumbnails. See docs/performance.md |

## Final verification (§3–§4, version 0.3.0)

Consolidated code review, rendered journeys (headless Chromium,
seeded users/libraries/posts/files/live/debates/contributions,
desktop+mobile, Arabic RTL + English LTR), full test suite,
production build, local staging smoke, and backup/restore
re-verification were run for the production-ready checklist.
Findings fixed: search-snippet stored XSS (S-8), moderation
action matrix in the UI, library-join `SQLITE_BUSY_SNAPSHOT`
500, Cargo manifest warnings. Human-only checks remain open:
by-eye UI review, usability sessions with unfamiliar users,
native-speaker locale review beyond Arabic/English, iOS Safari
real-device, Windows install, and `docker compose` on a Docker
host. No external production deployment has been made; that is
the owner's decision. Unresolved product decisions remain in
`docs/decisions.md`.
