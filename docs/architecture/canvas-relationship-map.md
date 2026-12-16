# Canvas Relationship Map — Animation and Interaction Specification

Khetm 𓋩𓅓𓉐 shows how one entity connects to the libraries, people and
social activity around it with a Canvas 2D relationship map
(`crates/frontend/src/components/relationship_map.rs`), used on the
content page's "In libraries" section. The map is an enhancement,
never the only route to the information.

## Data and layout

- Input is a list of `MapNode { id, kind, label, href }` built only
  from API DTOs the caller may already see (content node, owner,
  libraries from `GET /api/v1/nodes/{kind}/{id}/libraries`). The map
  invents no relationships and shows no participant rosters.
- Kinds: `content`, `library`, `person`, `post`, `live`, `debate`,
  `contribution`. Each kind has a legend entry with a localized label;
  colour is never the only encoding (labels and the list alternative
  carry the same information).
- Layout is deterministic and pure (`layout_positions`, unit-tested):
  node 0 at the centre, the rest on concentric rings whose radius
  grows with node count so labels stay apart. No physics simulation,
  so the same data always renders the same picture.
- At most `RELATIONSHIP_MAP_MAX_NODES` (60) nodes are drawn; beyond
  that a localized truncation note is shown and the list alternative
  remains complete.

## Animation

- One animation only: a soft pulse ring on the centre node.
- Time-based, not frame-count-based: phase is derived from elapsed
  time (`performance.now()` modulo `MAP_PULSE_PERIOD_MS`), so the
  pulse speed is identical at any refresh rate.
- Driven by `requestAnimationFrame`; the callback is cancelled on
  unmount and drawing pauses while the document is hidden.
- `prefers-reduced-motion: reduce` disables the animation loop
  entirely; the map still redraws statically on pan/zoom/selection.
- No other motion: pan, zoom and selection are immediate, with no
  easing that could fight the user's pointer.

## Interaction

- Pointer drag pans. Click/tap hit-tests (`hit_test`, unit-tested)
  and selects a node; the selected node is mirrored in an HTML detail
  line with a real "Open" link.
- Two-pointer pinch zooms around the pinch centre. Zoom is clamped to
  `MAP_ZOOM_MIN`..`MAP_ZOOM_MAX`.
- Wheel zoom requires Ctrl; plain wheel scrolls the page. The canvas
  never hijacks page scroll.
- Touch keeps vertical page scroll (`touch-action: pan-y`); horizontal
  drags pan and pinch zooms.
- Buttons provide zoom in, zoom out and reset view, each with a
  localized label and a touch target of at least `--touch-target`.
- Keyboard: the canvas is focusable with a localized `aria-label`
  describing the keys — arrow keys move selection, `+`/`-` zoom,
  `0` resets, Enter opens the selected node's link.

## Rendering and performance

- Responsive: CSS width is 100% (360 px tall, 300 px on small
  screens); the backing store is CSS size × `devicePixelRatio`
  (clamped) for HiDPI sharpness, and redraws on resize.
- Palette mirrors the design tokens (white/neutral surfaces, charcoal
  text, restrained gold `#ffb900`, live red) with light and dark
  variants selected from `data-theme`; constants live in
  `crates/frontend/src/constants.rs`.
- Labels are truncated for legibility on canvas; full labels are in
  the list alternative and the selected-node detail.
- Drawing is O(nodes) per frame with no allocations in the hot path
  beyond label strings; the node cap bounds worst-case cost.

## Accessible alternative

Below the canvas, the same nodes render as a semantic list: each row
has a select button (`aria-pressed` reflects selection) and, when the
node has a destination, an "Open" link. Selection state is shared
between canvas and list, so keyboard and screen-reader users get the
same information and actions without the canvas.

## Limitations

- Radial layout only; it does not show relationships between
  non-centre nodes.
- Very long labels truncate on canvas (full text in the list).
- The map reflects the first page of related libraries; "load more"
  in the section extends the list, and the map follows the loaded set
  up to the node cap.
