# Khetm — Feature Status vs Plan (2026-12-14)

| Capability | Status |
|---|---|
| File/folder upload, organize, versions, trash | Inherited, present |
| File sharing (inherited shares/grants) | Present; target model pending verification |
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
| Reports + moderation queue/actions | Stage 4, implemented: report targets, admin queue, restrict/unrestrict/remove/restore wired into blocked/soft-delete state. Gap closure added account suspension (admin suspend/unsuspend: login/API authentication rejected, sessions revoked, content/profile hidden from others and preserved, restore on unsuspend). Moderation/copyright procedure remains a policy decision (#10) |
| User blocking | Stage 4, implemented: mutual content invisibility through permission evaluation, follow/comment/feed/discovery guards |
| Notifications | Inherited, present |
| Post composer + walls UI | Gap closure: composer on Home (standalone + attachment) and library walls (associated posts); personal wall on profiles, library wall on library pages; followers/following pages; `/` lands on the Home feed for authenticated users (file browser at `/files`, "My Files" nav). Phase UI-2: content-primary feed cards with reactions, inline + `/posts/:id` post comments, report form, searchable multi-attachment composer, localized relative timestamps (see `ui-2-feed.md`) |
| HTTP route-level authorization tests | Gap closure: `crates/server/tests/authorization_api.rs` drives the production router for private-file invisibility, Read-without-Download, blocked content, suspension hide/restore, membership approval, and the members-only join fix |
| Libraries + profiles UI | Phase UI-3: discovery search/filter, Library Home hierarchy with section navigation and content browser, add-content picker, separated management area (sections, responsibilities, requests/invitations, members, settings/cover/transfer/delete), rich profile header with avatar, bio/website editing, block/unblock (see `ui-3-libraries.md`) |
| Content page UI | Phase UI-4: `/content/:id` connects preview/details with the social layer — owner/attribution + rights display, sharing mode and server-reported capabilities, follow file, related posts + composer entry point, contributions, live/debate summaries + create entry points, file comments and activity; attachment/node/search navigation opens the content page. Reader capabilities on node DTOs now come from the permission engine instead of owner flags (see `ui-4-content.md`) |
| Live / debates / contributions / search UI | Phase UI-5: `/live` + `/live/:id` (status filters, create/edit/start/end/cancel/delete, join/leave, session messages, external join URL labelled external — no in-platform streaming), `/debates` + `/debates/:id` (sides, join/leave, arguments + replies + reactions, close/reopen), `/contributions` + `/contributions/:id` (kind filters, shared create/edit form, provenance, node rights display/edit per owner/admin), unified search typed navigation for every returned kind, discovery rail detail/see-all links (see `ui-5-live-debates-search.md`) |
| Arabic/English + RTL/LTR | Frontend locales present; Stage 4 and gap-closure strings added in English and Arabic, RTL preserved. UI-2/UI-3/UI-4/UI-5 strings exist in all 9 locales; `libraries.*`/`profile.*`/`social.*`/`trust.*`/`content.*`/`rights.*`/`live.*`/`debates.*`/`contributions.*`/`search.*` key sets are synchronized across all 9 |

## Known limitations

- Live media transport (WebRTC/HLS), recording, and provider integration are not implemented; sessions expose a provider-agnostic external join URL only.
- Anyone who can read the associated content may start a live session or debate around it, including Selected content they can access; visibility follows the content (decision #3 default, open to revisit).
- Moderation mechanisms exist (including account suspension), but review policy, copyright procedure, and appeals are not defined — policy decision #10.
- The post composer's attachment picker searches the caller's own files across paginated results (bounded scan); public files of other users are not listed (no attachable-files endpoint).
- UI-2/UI-3/UI-4/UI-5 strings exist in all 9 locales (feed/post/trust/social, libraries, content, rights, live/debates/contributions/search keys backfilled into the lagging locales); some older surfaces still have keys only in English and Arabic.
