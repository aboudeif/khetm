# Unresolved product decisions

These stay decisions until the owner approves a direction. They
are not silently converted into implementation commitments.

1. Internal live streaming architecture/provider; live recording
   and storage. (Today: external HTTPS join URL only.)
2. Real-time updates for live messages / debate arguments
   (today: request/response + reload).
3. Participant rosters for live sessions/debates in production
   scope (today: counts only, no roster endpoint).
4. Private messaging (today: absent by decision).
5. Folder-level follow, comments, or activity (today: file-level).
6. Additional post visibility controls beyond the approved model.
7. Whether public content of others must be selectable in every
   attachment picker (today: composer picker = own + Public via
   attachable-files; contribution picker likewise).
8. Expansion of library/profile relationship views beyond agreed
   behaviour (today: following list is self-only).
9. Automatic repeat-infringement policy (today: documented manual
   procedure, no invented auto-policy — docs/moderation-copyright.md).
10. SDK direction: inherited Open Drive SDKs (`sdk/`, `sdks/`)
    still carry Open Drive naming; keep, rebrand, or drop is open.
11. Rebrand depth: crate names (`open-drive-core` etc.), binary
    name, session/CSRF cookie names and the Docker volume name
    retain Open Drive spellings as compatibility surfaces
    (renaming the volume or cookies would orphan data/sessions;
    renaming crates churns upstream merges). Env vars accept
    `KHETM_*` with `OPEN_DRIVE_*` as legacy alias. Renaming the
    rest is a deliberate, owner-approved migration, not a sweep.
12. Windows code signing (today: unsigned; options in
    docs/operations.md).

Preserved defaults unless explicitly changed: any user who can
read content may start a Live/Debate around it, including Selected
content; Public read does not imply Download; Follow does not
grant Read; Allow overrides Deny; No Rule is not Deny; Blocked is
the highest restriction.
