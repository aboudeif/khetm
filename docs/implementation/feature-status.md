# Khetm — Feature Status vs Plan (2026-12-14)

| Capability | Status |
|---|---|
| File/folder upload, organize, versions, trash | Inherited, present |
| File sharing (inherited shares/grants) | Present; target model pending verification |
| Private / Selected / Public modes | Stage 1, implemented |
| Centralized permission engine (Allow/Deny/No Rule) | Stage 1, implemented |
| Read vs Download capabilities | Stage 1, implemented |
| Libraries, sections, owner/responsible, membership | Stage 2, implemented |
| Follow users / libraries / files | Stage 2, implemented |
| Posts, comments, reactions | Stage 2, implemented (comments inherited on files) |
| Unified activity + walls (personal/library/discover/following) | Stage 3, implemented (activity events inherited) |
| Unified cross-entity search + discovery | Stage 3, implemented (file FTS inherited) |
| Live sessions around files/folders/libraries | Stage 4, implemented: schedule/start/end/cancel, host + participants, in-session messages, feed/search/discovery integration. No built-in media transport or recording; external HTTPS join URL seam only (decision #9 open) |
| Debates around content | Stage 4, implemented: optional sides, participants, one-level argument replies, reactions, feed/search/discovery integration |
| Contributions + provenance | Stage 4, implemented: contribution records, author/original-author/source attribution, optional attachment/version link, feed/search integration, library contributions view |
| Distribution-rights declarations | Stage 4, implemented: owner/author/authorized-distributor/unknown basis, original author, license note |
| Reports + moderation queue/actions | Stage 4, implemented: report targets, admin queue, restrict/unrestrict/remove/restore wired into blocked/soft-delete state. Moderation/copyright procedure remains a policy decision (#10) |
| User blocking | Stage 4, implemented: mutual content invisibility through permission evaluation, follow/comment/feed/discovery guards |
| Notifications | Inherited, present |
| Arabic/English + RTL/LTR | Frontend locales present; Stage 4 strings added in English and Arabic, RTL preserved |

## Known limitations

- Live media transport (WebRTC/HLS), recording, and provider integration are not implemented; sessions expose a provider-agnostic external join URL only.
- Anyone who can read the associated content may start a live session or debate around it, including Selected content they can access; visibility follows the content (decision #3 default, open to revisit).
- Moderation mechanisms exist, but review policy, copyright procedure, appeals, and account suspension for user-target reports are not defined or implemented.
- HTTP route-level tests are still missing; Stage 4 coverage is service-level unit/integration/security tests plus CI.
- Earlier gaps remain: post composer UI, personal/library wall UI pages, library cover upload, ownership transfer, approval/invitation membership workflow, followers/following UI.
