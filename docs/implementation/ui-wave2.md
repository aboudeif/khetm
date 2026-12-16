# UI Wave 2 — Frontend/UI + Canvas (2026-12-16)

Wave 2 consumes the Wave 1 backend contracts
(`docs/architecture/backend-core-wave1.md`) in the Leptos frontend.
Status is IMPLEMENTED, not VERIFIED: rendered journey/screenshot
verification is the final wave.

## What changed

- **Anonymous public browsing**: the shell no longer redirects every
  visitor to login. Public routes (Discover, search, posts, content,
  libraries, profiles, live, debates, contributions, share links)
  render for anonymous visitors; private routes redirect to `/login`
  only after the session probe resolves. Anonymous users see sign-in
  prompts or disabled controls with explanations instead of mutations
  that would fail. A skip link targets `#main-content`.
- **Shared states**: `components/states.rs` provides loading skeleton,
  empty, error-with-retry, cursor load-more (with end-of-list), and
  sign-in prompt components, styled from the design tokens
  (white/neutral surfaces, charcoal text, restrained gold).
- **Feed/composer**: Discover/Following and category filters sync with
  the URL; cursor load-more appends without duplicates; the Following
  empty state points new users to Discover. The composer keeps a
  visible Publish button, a per-context localStorage draft (restored
  after reload, cleared only on success, preserved on error), a
  character counter, attachable-files picker (own + public) with
  metadata/previews/remove and cursor load-more, and upload-new with
  size validation, progress and failure states. Single-flight submit
  is retained; a published post appears without manual refresh.
- **Posts/comments/reactions**: author/admin post edit/delete with
  confirmation, report for other signed-in users, cursor-paginated
  post comments with report actions, anonymous reaction counts with
  disabled controls, capability-driven content actions
  (comment/broadcast/debate/print).
- **Content pages**: Read vs Download vs Print are separate
  capability-gated actions; Follow File is seeded from the DTO with a
  follower count and a "following does not grant read access" hint;
  owner/uploader/original-author attribution is distinguished;
  "In libraries" consumes the node-libraries endpoint and renders the
  canvas relationship map plus its list alternative; related
  posts/contributions/live/debates are cursor-paginated; social
  activity is separated from the audit timeline.
- **Libraries/profiles**: members list is cursor-paginated;
  follow ≠ join is explained in discovery and the library header;
  owner and follower counts render from DTOs; anonymous create/join/
  invitation surfaces become sign-in prompts. Followers/following are
  cursor-paginated with avatars; block/report are anonymous-guarded.
  Selected content stays hidden from non-members (backend-enforced).
- **Live/debates/contributions**: list and detail surfaces are
  cursor-paginated (sessions, messages, debates, arguments,
  contributions); anonymous create/join/compose surfaces are guarded;
  participant/viewer counts only — no rosters; the external join URL
  is labelled external and internal streaming is never claimed;
  live messages and debate arguments are reportable; contribution
  provenance is shown and rights declarations are labelled as not
  legal proof.
- **Search**: query/type sync with the URL, structured hit cards use
  embedded summaries (covers, avatars, owners, counts), cursor
  load-more without duplicates, shared states.
- **Notifications**: `/notifications` lists all 16 kinds localized,
  with read/unread, mark-all-read, cursor load-more, preferences link,
  and navigation that respects revoked access (`target_accessible`
  false shows an unavailable explanation and never navigates to the
  target). The header popover links to the full page.
- **Moderation**: report submission for all 12 targets, including the
  structured copyright intake (claimant name/contact/original work,
  optional evidence URL; contact is moderation-only and a claim is
  never shown as proof). `/moderation` is the admin queue (reports
  with status filter, dismiss/restrict/unrestrict/remove/restore/
  suspend/unsuspend, appeals approve/reject, audit trail, suspend by
  user ID); `/reports` shows the reporter's own reports; `/appeals`
  submits and lists appeals. Non-admins see an explanation; the
  backend re-checks every action.
- **Canvas**: relationship map per
  `docs/architecture/canvas-relationship-map.md` — rAF time-based
  pulse, pointer/touch pan, pinch and Ctrl+wheel zoom (no scroll
  hijack), hit-testing, HiDPI responsive rendering, controls, legend,
  reduced-motion support, keyboard operation and a semantic list
  alternative.
- **i18n/a11y**: 159 new keys in all 9 locales (English and Arabic
  fully translated; other locales carry the English text pending
  native review, key/placeholder parity CI-gated). Logical CSS
  properties keep RTL/LTR correct; focus-visible, touch targets and
  reduced-motion rules come from the token layer.

## Limitations

- Not VERIFIED: no rendered screenshots or journey verification yet
  (final wave).
- Non-English/Arabic strings added in this wave are English pending
  translation review; parity of keys/placeholders is enforced.
- Library management member pickers (responsibilities, removal,
  ownership transfer) still load the first members page for their
  select lists; the public members list is fully paginated.
- Live remains external-URL only; no internal streaming or recording.
  Participant rosters remain unresolved (counts only).
