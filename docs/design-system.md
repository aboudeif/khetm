# Khetm design system & UX patterns

Source of truth in code: `crates/frontend/src/styles.css` (tokens),
`crates/frontend/src/components/` (shared components),
`crates/frontend/src/components/states.rs` (shared states).

## Visual direction
White/neutral surfaces, charcoal typography, restrained
yellow/golden accent (`#ffb900`). Light is the default theme;
dark and system themes are supported. Tokens cover color (incl.
semantic danger/success), typography, spacing, radius, shadow,
breakpoints, focus ring, touch targets and motion. Components
must use tokens — one-off colors/sizes are review findings.

## Shared patterns
- **States**: every list/page uses the shared loading skeleton,
  empty, error-with-retry, load-more and end-of-list components;
  anonymous visitors get a sign-in prompt instead of a dead end.
- **Cards**: feed, file, folder, library, post, user and
  contribution cards share structure (author/owner, time, context,
  actions) and capability-driven controls — the server decides,
  the UI only reflects.
- **Composer**: visible Publish action, attachment previews with
  metadata and removal, upload progress/failure, per-context draft
  preservation, single-flight submission.
- **Feedback**: every action shows loading, success or an
  actionable error; no inert controls, no fake functionality.
- **Navigation**: global wall, libraries, content pages, profiles,
  live/debates/contributions, notifications, moderation (admin),
  settings; mobile bottom nav + drawer; skip link for keyboard.

## Accessibility & i18n
Semantic HTML, visible focus, aria labels on icon controls,
reduced-motion support, logical CSS properties for RTL/LTR.
9 locales (en, ar, fr, es, de, pt, tr, ru, hi) with CI-gated
key/placeholder parity; English/Arabic are translated, other
locales carry English for newer strings pending native review.
Canvas (content relationship map) always ships with keyboard
controls, a legend and a list alternative; essential information
is never canvas-only.

## Honest labels
External live join URLs are labelled external; rights declarations
are labelled as claims, not proof; Follow is explained as not
granting read access; Read/Download/Print are separate controls.
