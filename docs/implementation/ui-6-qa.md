# Khetm — Phase UI-6: Quality Assurance (final phase)

Date: 2026-12-15. Baseline: `main` at `036da6b` (UI-5 merged,
PR #31; UI-0..UI-5 = PRs #26–#31).

Method note, stated honestly: this environment has no local
browser for screenshots, so the desktop/tablet/mobile and
RTL/LTR "visual review" is Playwright assertions against the
real server + built frontend in CI (`tests/e2e/qa.spec.ts`),
plus static audits of the source (headings, alt text, dialog
labels, hardcoded strings, locale parity). No screenshot
evidence exists; layout claims below are exactly what the
assertions check, nothing more.

## 1. Responsive QA (`tests/e2e/qa.spec.ts`)

Seven main surfaces — home feed, library home, content page,
live detail, debate detail, unified search, profile — seeded
through the API, visited at three widths. Each visit asserts
the surface renders, has exactly one non-empty `<h1>`, and has
no horizontal overflow (`scrollWidth - innerWidth <= 1`).

- Desktop 1280×800: sidebar visible, no bottom nav/hamburger;
  the recommendations rail sits beside the feed (rail x > feed x).
- Tablet 800×1000: compact icon rail (sidebar ≤ 90px, nav links
  keep `aria-label`s while text labels are hidden), no bottom
  nav; the feed rail collapses to one column below the feed.
- Mobile 390×844: bottom nav + hamburger visible on every
  surface; bottom-nav items and feed tabs are ≥ 44px touch
  targets; the drawer opens from "More", closes with Escape,
  and — defect fix below — is `visibility: hidden` while
  closed so its links leave the tab order.

Existing `shell.spec.ts` (UI-1) already covered nav order,
drawer open/close paths, and shell-level RTL; UI-6 extends the
same checks to the content surfaces themselves.

## 2. Localization QA

Programmatic parity check over the effective locale tables
(base file + `redesign.json` additions, exactly what
`i18n::tables()` merges):

- Before UI-6: en/ar 978 effective keys; de/es/fr/hi/pt/ru/tr
  929 each — the same 49 legacy keys missing in each of the
  seven (343 entries), all silently covered by hardcoded
  English fallbacks in `i18n.rs`. Placeholder sets already
  matched everywhere; no empty values.
- Fix: all 49 keys backfilled with real translations into the
  seven lagging locales (`redesign.json`). After: **all nine
  locales at 978 effective keys, zero missing, zero extra,
  zero placeholder mismatches, zero empty values.**
- CI gate: new unit test
  `all_locales_have_identical_key_sets_and_placeholders` in
  `crates/frontend/src/i18n.rs` asserts key-set + placeholder
  parity for every locale on every `cargo test` run, so a key
  added to one locale only now fails CI. The English fallback
  table in `i18n.rs` stays as a safety net but is no longer
  load-bearing for any shipped key.
- Hardcoded-string audit of the new UI code (feed, libraries,
  profile, content, live, debates, contributions, nav): no
  literal user-facing text nodes, no literal
  placeholder/title/aria-label copy (one `placeholder="https://"`
  URL hint, not copy). All strings go through `tr`/`tr_params`.
- Runtime: Arabic RTL + English LTR exercised on all seven
  main surfaces in `qa.spec.ts` (dir/lang attributes, Arabic
  nav label, no overflow, one h1 each), switching both ways
  through the settings menu.

Remaining localization limitation: translation *quality* of
the seven non-en/ar locales (including the 49 backfilled keys)
has not had native-speaker review; a handful of values are
intentionally identical to English (brand name, language
names, format names like MP4, cognates like "Live"/"Debates"
in some locales).

## 3. Accessibility QA

Static audit + runtime assertions:

- Headings: every main surface now has exactly one `<h1>`
  (defect fixes below). Section headings are `<h2>`/`<h3>`.
- Named controls: runtime audit on home, library home and
  content page — every visible button/link has an accessible
  name (aria-label, title, or text). Zero offenders.
- Images: every `<img>` in the frontend carries `alt`
  (content name for previews/thumbnails/lightbox; empty alt +
  error fallback for decorative avatars/covers). Runtime audit
  confirms zero images without alt on the three surfaces above.
- Dialogs/drawers: the generic `Dialog`, help dialog,
  notifications popover and date picker carry
  `role="dialog"` + localized `aria-label`; the help dialog is
  asserted labelled and Escape-closable at runtime. The mobile
  drawer is a labelled nav region; its toggle buttons carry
  `aria-expanded`.
- Keyboard: Tab reaches the feed Following toggle with a
  visible focus outline (`:focus-visible` global rule), Space
  activates it (`aria-pressed` flips). Shell nav keyboard path
  was already covered by `shell.spec.ts`.
- Status not by color alone: live/debate status chips and the
  content sharing-mode label all render localized text —
  asserted non-empty at runtime.
- `prefers-reduced-motion`: global rule caps transitions at
  0.01ms; asserted under emulated reduced motion on mobile.

### Defects found and fixed in UI-6

1. **Home feed had no `<h1>`** — added a visually-hidden
   heading (`nav.home`), keeping the reference design's
   title-less feed.
2. **Live/debate/contribution detail titles were `<strong>`
   inside a `<p>`** — no heading on those pages. Now the
   detail title (with its status chip) is the page `<h1>`.
3. **Closed mobile drawer stayed keyboard-focusable
   off-canvas** — `visibility: hidden` while closed (flipping
   after the slide-out transition), visible immediately on
   open. Asserted in `qa.spec.ts`.
4. **Toggle-button groups misused `role="tablist"`** (feed
   Discover/Following, feed categories, search types, shared
   `FilterTabs`) while children are `aria-pressed` buttons,
   not tabs. Role removed; the toggle semantics were already
   correct. (Real tablists in the inspector/share dialogs use
   `role="tab"` + `aria-selected` and were left alone.)
5. **49 locale keys missing × 7 locales** — backfilled, see §2.
6. **Dialogs never received focus, so Escape did not close
   them** (found by the new e2e test: the keydown handler sits
   on the dialog element, but focus stayed on the opener; the
   `autofocus` attribute does not fire for dynamically
   inserted elements). The help dialog now closes on a global
   Escape listener (same pattern as the mobile drawer) and
   moves focus to its close button on open; the generic
   `Dialog` shell focuses its close button on mount (lightbox
   pattern). The file-comments and activity-history dialogs
   gained the `aria-label` they were missing.
7. **Settings General/Storage/Sync/Advanced tabs never
   mounted** (found by the new settings regression test:
   neither the tab chip nor the `?tab=general` deep link ever
   rendered the language/theme cards; CI DOM diagnostic
   showed an empty main column with the General chip active).
   Root cause: the Compression tab's `Show`/article closing
   tags sat after the Advanced tab, so the General, Storage,
   Sync and Advanced panels were nested inside the
   Compression panel and unmounted with it. The closing tags
   now sit at the end of the Compression card. Tab chips and
   the language select also gained `data-testid`s.

## 4. Interaction / regression QA (plan §10)

Existing coverage was inventoried before adding anything;
only the missing critical path was added. Playwright suite:
72 tests before UI-6, **79 after** (+7 in `qa.spec.ts`), no
existing test weakened or deleted.

| §10 area | Coverage |
|---|---|
| Upload/download | `upload.spec.ts` (8: multipart, tus resume/pause/cancel/refresh, dedup versioning), owner download in `content.spec.ts`, anonymous share download in `share.spec.ts` |
| File preview | `views.spec.ts` (lightbox keyboard/focus restore, music/video players + fallbacks), document preview in `content.spec.ts` |
| Sharing | `share.spec.ts` (6: viewer, hide-download, revoke, password, email lookup, file-drop) |
| File comments | `comments.spec.ts` (4: thread/reply/resolve, edit/tombstone, resolved lock, author/timestamp) |
| Favorites | `content.spec.ts` regression (toggle + `/favorites` listing) |
| Trash | `content.spec.ts` regression (trash + `/trash` listing); restore UI strings localized in §2 |
| Search | `search.spec.ts` (4) + unified typed navigation in `social-detail.spec.ts` |
| Account/settings | **was the gap** — only menu language switching was covered. UI-6 adds: settings page h1/no-overflow, language select ar↔en direction, theme cards (dark/light `data-theme` + `aria-pressed`), notifications tab server-driven toggle flip, security tab labelled password fields + submit |
| Feed/libraries/profiles/live/debates | `feed.spec.ts` (6), `libraries.spec.ts` (5), `profiles.spec.ts` (5), `social-detail.spec.ts` (7) per §10 lists |

## 5. Definition of done (plan §11) and final outcome (§13)

Per phase UI-0..UI-6: UI implemented on real API interactions,
loading/error/empty states, localization in all nine locales
(now parity-gated in CI), responsive behavior asserted at
three widths in both directions, server authorization
respected (invisible records answer not-found in the UI),
Playwright coverage passing in CI, existing file management
intact (regression table above).

What a user can now do, end to end: discover people, files
and libraries (home feed with Discover/Following + category
filters, recommendations rail, unified search with typed
navigation for every returned kind); follow users, libraries
and files; publish posts with searchable attachments and
discuss them (reactions, inline + detail comments, report
form); explore libraries and their sections (Library Home,
section navigation, content browser, membership/invitation/
responsibility management); open a content page that connects
preview, owner/attribution, rights, sharing capabilities,
related posts, contributions, live/debate entry points and
file comments; participate in live sessions (schedule, join,
messages, external join link labelled external) and debates
(sides, arguments, replies, reactions); contribute sources
and corrections with provenance; and navigate all of it on
desktop, tablet and mobile, in Arabic RTL or English LTR.

Remaining limitations, honestly:

- **Live transport is undecided** (product decision #9): no
  in-platform streaming/recording; sessions expose an external
  HTTPS join URL only, labelled as external. No fake video.
- **Thin DTOs** (audit §5): social summaries carry no avatar
  URL (initials avatars), attachment previews have no
  size/thumbnail/page count, library summaries have no
  cover/description, unified-search hits are title+subtitle
  for post/live/debate/contribution/user kinds. Navigation is
  complete; rich cards need backend contract additions.
- **List endpoints without cursors** (`/posts`,
  `/live-sessions`, `/debates`, `/contributions`, `/libraries`):
  listing pages show the first server-capped page; feed,
  walls and search do paginate by cursor. Post comments, live
  messages and debate arguments are limit-only.
- **No "my live/debates" filter** on the backend; contributions
  filter by author. Composer attachment picker searches the
  caller's own files only (no attachable-files endpoint).
- **Moderation/copyright policy** (decision #10) is still a
  policy choice: mechanisms exist, procedure/appeals do not.
- **No screenshot-based visual review** was possible in this
  environment; responsive/RTL claims rest on the Playwright
  assertions above. A human pass on real devices is still
  worthwhile before public launch.
- Non-en/ar translation quality has not had native review.
- Windows package is unsigned (SmartScreen prompt); first
  registered account is a regular user (no admin bootstrap).

## 6. Release

Windows release **v0.2.0** is cut from `main` after this
phase merges, via the existing tag-triggered release workflow
(server exe + trunk frontend + start.bat, smoke-tested on the
Windows runner). Asset and size are recorded in the project
checklist/progress sheet, not here, so this document does not
go stale if a patch release supersedes it.
