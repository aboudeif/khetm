# Khetm — Technical Debt & Open Questions (updated 2026-12-16, Wave 3)

Resolved since the 2026-12-14 version: centralized authorization
and independent Download (Wave 1), membership policies, multiple
Responsibles, Selected discoverability, moderation/copyright
procedure documentation (docs/moderation-copyright.md), env-var
rebrand (`KHETM_*` with legacy alias). Remaining open questions
are tracked in docs/decisions.md; the list below is kept for
history where it does not contradict that file.

## Inherited-code debt to verify in Stage 1
- Whether inherited shares/grants enforce authorization centrally or per
  route; every access path (preview, download, streaming, thumbnails,
  temp links, background jobs) must use one permission engine.
- Whether download is authorized independently from read today.
- Stale-authorization risk: membership/share changes must affect the next
  access check immediately; audit any caching.
- SDKs/examples inherited from Open Drive: direction undecided.
- Rebranding leftovers (crate name `open-drive-core`, config names,
  commands) — rename deliberately, preserving upstream merge ability
  where wanted (one-way: Open Drive Apache-2.0 -> Khetm AGPL-3.0).

## Unresolved product decisions (do not invent; ask owner)
1. Library visibility & membership policies (open/approval/invitation)
2. Selected-file discoverability via public library listings
3. Live/debate initiation on Selected files vs public only
4. Permission defaults for new capabilities
5. Public access includes download by default?
6. Owner appoints/removes Responsibles independently?
7. Multiple Responsibles per section?
8. Post visibility & privacy rules
9. Live transport & recording policies
10. Moderation/copyright dispute procedures
11. One file in multiple sections of the same library?
