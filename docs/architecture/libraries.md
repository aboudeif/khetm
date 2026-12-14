# Khetm — Libraries & Governance (Stage 2)

Status: implemented in Stage 2 (migration 0036,
`crates/core/src/services/libraries.rs`, routes under
`/api/v1/libraries`). Master plan §4.3, §4.4, §6.

## Model

- A **library** (name, description, cover hash, owner, visibility,
  membership policy) organizes and references user-owned content.
  It never owns files; deleting a library never deletes originals.
- **Sections** are one level only: libraries cannot contain
  libraries, sections cannot contain sections, sections own
  nothing. Deleting a section moves its references to the
  unsectioned area.
- **Roles**: Owner (whole library) and Responsibles, scoped to the
  whole library or to one/more sections. No other admin levels.
  Library settings, membership removal and responsible assignment
  are owner/admin; section creation/deletion is owner/admin/
  whole-library responsible; a section responsible manages content
  and renames within their section.
- **Membership** is a dynamic access group. The owner is a member
  row from creation and can neither leave nor be removed. Leaving
  or being removed drops responsibilities and revokes derived
  access on the next permission check (no caching).
- **Content references** point at files/folders without copying or
  re-owning them. The same node may be referenced by many
  libraries and by multiple sections of one library.

## Access rules

- Private, blocked or trashed nodes can never be referenced.
- A Selected node may only be added by its owner (or admin):
  referencing it grants every current and future member **Read**
  (not Download) through the permission engine, evaluated live.
  Folder references cover their subtree, mirroring grant
  inheritance.
- A Public node may be added by its owner or by a manager of the
  target scope.
- Adding requires library membership. Removing a reference is
  allowed for the node owner, library owner, scope responsible, or
  admin; it ends access derived from that library immediately.
  Independent grants and explicit permission rules stay valid.
- Library-subject permission rules (Stage 1 schema) are now
  enforced against live membership; e.g. a library `download`
  allow rule gives members download on that node.
- A referenced node cannot be set Private until it is removed
  from all libraries (plan §6).
- Library content listings only show references whose node the
  caller can read — Selected content is invisible, metadata
  included, to non-members.

## Defaults for unresolved decisions

- #1 visibility/membership: default `public` + `open`. `members`
  visibility hides the library from non-members (404, no oracle),
  including the join endpoint — knowing the id never admits.
  `approval` libraries collect join requests
  (`POST /libraries/{id}/join-requests`) decided by the owner, an
  admin, or a whole-library responsible; `invitation` libraries
  admit through manager-issued invitations the invitee accepts
  (`/me/library-invitations`). Managers may also invite under
  `approval`/`open` as an override (documented default). An
  invitation reveals the library's name to the invitee even when
  members-only; acceptance is the visibility exception. One pending
  request/invitation per (library, user); decided rows are history.
  Every admission path records the same join activity + audit event.
- Ownership transfer (`POST /libraries/{id}/transfer-ownership`,
  owner/admin, target must be a member): the previous owner stays a
  member, responsibilities are preserved.
- Cover image (`PUT/GET/DELETE /libraries/{id}/cover`): avatar
  pattern — sniffed image, avatar size cap, blob-store bytes with a
  refcounted row; `cover_url` on the library DTO. Reading a cover
  requires the library to be viewable.
- #2 Selected discoverability: not discoverable (see listings).
- #6 owner appoints/removes responsibles independently: yes.
- #7 multiple responsibles per section: allowed.
- #11 one file in multiple sections of a library: allowed.
