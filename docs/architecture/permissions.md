# Khetm — Sharing & Permission Model (Stage 1)

Status: implemented incrementally in Stage 1. This document is the
contract; `crates/core/src/permissions.rs` is the single evaluation
point. No access path may invent its own authorization logic.

## Audit of the inherited model (pre-Stage 1)

- `shares` (0009): anonymous link shares — token, role
  viewer/editor/uploader, optional password, expiry, download limit,
  `hide_download`, revocation. Checked by the shares service only.
- `grants` (0026): recipient grants — one user, one node (file or
  folder), role viewer/editor. Folder grants cover the subtree;
  nearest granted ancestor wins; a direct grant wins over inherited.
- Access checks were owner/admin/grantee checks spread across
  `services/mod.rs` (`user_has_file_access`, `require_file_access`,
  `require_file_read_access`, folder twins), `services/grants.rs`
  (`require_edit`), and inline owner/admin comparisons in
  `services/files.rs` and elsewhere. Read and download were the same
  decision for grantees; there was no public mode, no blocked state,
  and no per-capability rules.

## Target model

### Sharing modes (per file and per folder)
- **Private** — only the owner (and admins) can access. No external
  sharing, no library references (Stage 2).
- **Selected** — shared with specific users (grants / direct rules)
  and libraries as dynamic membership groups.
- **Public** — readable by everyone, including anonymous callers.

Migration 0035 backfills: nodes with an existing grant or a live
(non-revoked) share link become `selected`; everything else becomes
`private`. Existing access is preserved exactly. Creating a grant or
a link share on a private node promotes it to `selected` (existing
flow preserved). Setting a node back to `private` makes its grants
and links inert until the mode changes again; nothing is deleted.

### Capabilities
Independent capabilities: `read`, `download`, `comment`, `broadcast`,
`debate`, `share`, `print`. **All seven are enforced** through the
central engine (Wave 1 closed the earlier defined-but-unenforced
gap): comment creation, live-session creation (Broadcast), debate
creation (Debate), share/grant creation (Share) and
`GET /files/{id}/print` (Print) each check their capability.
Defaults: a reader may comment, broadcast and debate around
content they can read — including Selected content — unless an
explicit rule says otherwise (documented product default); Print
follows Download unless an explicit print rule exists; Share
requires ownership/admin or an explicit allow. Anonymous callers
are read-only on Public content and hold no other capability.
Follow never grants Read.

### Rules and aggregation
`permission_rules` rows grant or deny one capability to one subject
(`user`, `library`, or `public`) on one node. Absence of a rule is
**No Rule**, which is not Deny. Aggregation is
**Allow-Overrides-Deny**: if any applicable source allows, the result
is Allow, even if another source denies.

Allow sources, by capability:
- Owner / admin: all capabilities (except blocked, below).
- Grant role viewer/editor: `read` and `download`.
- Public mode: `read` for everyone. Public `download` is **not**
  implied (unresolved decision #5) — it needs an explicit
  public-subject allow rule, a grant, or ownership.
- Explicit allow rules for the user, for a library the user belongs
  to (live membership), or for the public subject (Public mode
  only).
- Library membership (Stage 2): a Selected/Public node referenced
  by a library the caller belongs to — directly or via an ancestor
  folder — is readable by that member. Read only; download needs
  an explicit allow. See `docs/architecture/libraries.md`.

### Evaluation order (`can`)
1. Node missing or trashed → no access.
2. Blocked → deny for everyone except admins (moderation state;
   Stage 4 owns the workflow that sets it).
3. Owner or admin → allow.
4. Private → deny.
5. Any applicable allow source (above) → allow.
6. Otherwise deny.

### Access paths
Preview/content, download (attachment and `?download=1`), folder ZIP
download, thumbnails/media, share-link preview/download, search
visibility, and background jobs that expose content all evaluate
through this engine. Download is authorized separately from read.
Frontend visibility is never an authorization mechanism. Membership
or grant changes take effect on the next check (no auth caching).

### Unresolved decisions touching this model
- #4 permission defaults for new capabilities (current default:
  deny without an allow source).
- #5 public download by default (current: no; explicit rule needed).

<!-- Stage 1 wiring merged via PR #3. -->
