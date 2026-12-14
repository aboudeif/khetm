# Contributions & Rights — Design Contract (Stage 4)

Master plan §7.5, §10. Implementation:
`crates/core/src/services/contributions.rs`, migration
`0042_contributions_rights.sql`, routes under
`/api/v1/contributions` and `/api/v1/nodes/{kind}/{id}/rights`.

## Contributions

A contribution is a useful addition related to one file, folder,
or library: `source`, `correction`, `translation`,
`supporting_document`, `updated_version`, `research_note`, or
`other`. It retains its author and provenance — `original_author`,
`source_note`, an optional attachment reference (contributor's
own or Public file, never a copy), and an optional `version_id`
linking an updated-version contribution to the exact file version
it describes.

Load-bearing rules:

- **Ownership stays intact** (Stage 4 acceptance): contributing
  changes no ownership, sharing mode, or permission of the
  original, and a contribution is never confused with ownership.
- **Visibility follows the associated content**; invisible
  contributions answer `NotFound`. Attachments the caller cannot
  read are omitted from views. Removed contributions (moderation)
  are visible to admins only.
- Creating a contribution records one `contribution_created`
  social activity (Contributions feed tab, walls, search).

## Distribution-rights declarations (§10)

Owner, original author, uploader, and authorized distributor are
distinct roles. One current declaration per file/folder states
the basis (`owner` | `author` | `authorized_distributor` |
`unknown`), the original author, and a license note. Only the
node owner (or admin) writes it; anyone who can read the node
reads the attribution. A declaration is attribution data, not a
legal determination — the plan is explicit that user
responsibility alone does not eliminate platform obligations, so
disputes go through reports/moderation (decision #10 procedure
still Abdallah's to set; the mechanism exists).

## API

`POST/GET /contributions` (filters: `node_kind`+`node_id`,
`author_id`, `kind`), `GET/PATCH/DELETE /contributions/{id}`,
`GET/PUT /nodes/{node_kind}/{node_id}/rights`.
Creation is rate-limited on the social-write budget. Every
mutation writes an audit event (`contribution.*`, `rights.declared`)
in the same transaction.
