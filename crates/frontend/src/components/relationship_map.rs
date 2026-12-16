//! Relationship map (§2.16): a Canvas 2D graph showing how one
//! entity (a file/folder, a library) connects to the libraries,
//! people and social activity around it. Specification:
//! `docs/architecture/canvas-relationship-map.md`.
//!
//! Canvas is never the only way to reach the information: the
//! same nodes render as a semantic list of links below the
//! canvas, selection is mirrored in an HTML detail line, and
//! every control is a real button. Animation is a single
//! time-based pulse on the centre node via
//! `requestAnimationFrame`, cancelled on unmount, paused when
//! the document is hidden, and disabled entirely under
//! `prefers-reduced-motion`. Wheel zoom requires Ctrl (plain
//! wheel scrolls the page — no scroll hijack); touch keeps
//! vertical page scroll (`touch-action: pan-y`) while
//! horizontal drags pan and pinch zooms.

use leptos::prelude::*;

#[cfg(target_arch = "wasm32")]
use crate::constants::{
    MAP_ACCENT, MAP_DARK_BG, MAP_DARK_EDGE, MAP_DARK_MUTED, MAP_DARK_TEXT, MAP_LIGHT_BG,
    MAP_LIGHT_EDGE, MAP_LIGHT_MUTED, MAP_LIGHT_TEXT, MAP_LIVE, MAP_PULSE_PERIOD_MS,
};
use crate::constants::{
    MAP_CENTER_RADIUS_PX, MAP_NODE_RADIUS_PX, MAP_ZOOM_MAX, MAP_ZOOM_MIN, MAP_ZOOM_STEP,
    RELATIONSHIP_MAP_MAX_NODES,
};
use crate::i18n::tr;

/// One node in the relationship map. `kind` is one of
/// `content` | `library` | `person` | `post` | `live` |
/// `debate` | `contribution` (legend + shape/colour coding).
#[derive(Debug, Clone, PartialEq)]
pub struct MapNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub href: Option<String>,
}

/// Deterministic radial layout: node 0 at the centre, the rest
/// on concentric rings. Pure and unit-tested; positions are in
/// world units where the ring radius grows with node count so
/// labels stay apart.
pub fn layout_positions(count: usize) -> Vec<(f64, f64)> {
    if count == 0 {
        return Vec::new();
    }
    let mut positions = vec![(0.0, 0.0)];
    let ring_capacity = 8usize;
    let mut placed = 1usize;
    let mut ring = 1usize;
    while placed < count {
        let in_ring = ring_capacity.min(count - placed);
        let radius = 150.0 * ring as f64;
        for index in 0..in_ring {
            let angle = (index as f64 / in_ring as f64) * std::f64::consts::TAU
                - std::f64::consts::FRAC_PI_2
                + (ring as f64 * 0.35);
            positions.push((radius * angle.cos(), radius * angle.sin()));
            placed += 1;
        }
        ring += 1;
    }
    positions
}

/// Hit test in world coordinates: the nearest node whose disc
/// contains the point, centre node with its larger radius.
pub fn hit_test(positions: &[(f64, f64)], point: (f64, f64)) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (index, (x, y)) in positions.iter().enumerate() {
        let radius = if index == 0 {
            MAP_CENTER_RADIUS_PX
        } else {
            MAP_NODE_RADIUS_PX
        };
        let distance = ((point.0 - x).powi(2) + (point.1 - y).powi(2)).sqrt();
        if distance <= radius && best.is_none_or(|(_, best_distance)| distance < best_distance) {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

fn kind_label_key(kind: &str) -> &'static str {
    match kind {
        "library" => "map.kind.library",
        "person" => "map.kind.person",
        "post" => "map.kind.post",
        "live" => "map.kind.live",
        "debate" => "map.kind.debate",
        "contribution" => "map.kind.contribution",
        _ => "map.kind.content",
    }
}

#[derive(Clone, Copy)]
struct ViewState {
    scale: RwSignal<f64>,
    offset_x: RwSignal<f64>,
    offset_y: RwSignal<f64>,
    selected: RwSignal<Option<usize>>,
}

#[component]
pub fn RelationshipMap(nodes: Vec<MapNode>, title_key: &'static str) -> impl IntoView {
    let truncated = nodes.len() > RELATIONSHIP_MAP_MAX_NODES;
    let nodes: Vec<MapNode> = nodes.into_iter().take(RELATIONSHIP_MAP_MAX_NODES).collect();
    let positions = layout_positions(nodes.len());
    let view_state = ViewState {
        scale: RwSignal::new(1.0),
        offset_x: RwSignal::new(0.0),
        offset_y: RwSignal::new(0.0),
        selected: RwSignal::new(if nodes.is_empty() { None } else { Some(0) }),
    };
    let canvas_ref: NodeRef<leptos::html::Canvas> = NodeRef::new();
    let nodes = StoredValue::new(nodes);
    let positions = StoredValue::new(positions);
    // Active pointers for pan/pinch: (pointer_id, x, y).
    let pointers: StoredValue<Vec<(i32, f64, f64)>> = StoredValue::new(Vec::new());
    let drag_moved: StoredValue<bool> = StoredValue::new(false);
    let pinch_distance: StoredValue<Option<f64>> = StoredValue::new(None);

    // Draw loop: rAF while mounted; a single static draw under
    // reduced-motion. Redraws also happen on state change via
    // the Effect below, so interaction never waits for a frame.
    #[cfg(target_arch = "wasm32")]
    {
        use std::cell::RefCell;
        use std::rc::Rc;
        use wasm_bindgen::JsCast;
        use wasm_bindgen::closure::Closure;

        let reduced_motion = web_sys::window()
            .and_then(|window| {
                window
                    .match_media("(prefers-reduced-motion: reduce)")
                    .ok()
                    .flatten()
            })
            .is_some_and(|query| query.matches());
        let draw = move || {
            if let Some(canvas) = canvas_ref.get() {
                draw_map(
                    &canvas,
                    &nodes.get_value(),
                    &positions.get_value(),
                    view_state,
                );
            }
        };
        Effect::new(move |_| {
            let _ = view_state.scale.get();
            let _ = view_state.offset_x.get();
            let _ = view_state.offset_y.get();
            let _ = view_state.selected.get();
            draw();
        });
        if !reduced_motion {
            let frame: Rc<RefCell<Option<Closure<dyn FnMut()>>>> = Rc::new(RefCell::new(None));
            let frame_clone = frame.clone();
            let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let cancelled_clone = cancelled.clone();
            *frame.borrow_mut() = Some(Closure::new(move || {
                if cancelled_clone.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let hidden = web_sys::window()
                    .and_then(|window| window.document())
                    .is_some_and(|document| document.hidden());
                if !hidden {
                    draw();
                }
                if let (Some(window), Some(callback)) =
                    (web_sys::window(), frame_clone.borrow().as_ref())
                {
                    let _ = window.request_animation_frame(callback.as_ref().unchecked_ref());
                }
            }));
            if let (Some(window), Some(callback)) = (web_sys::window(), frame.borrow().as_ref()) {
                let _ = window.request_animation_frame(callback.as_ref().unchecked_ref());
            }
            on_cleanup(move || {
                cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            });
        }
    }

    let zoom = move |factor: f64| {
        view_state
            .scale
            .update(|scale| *scale = (*scale * factor).clamp(MAP_ZOOM_MIN, MAP_ZOOM_MAX));
    };
    let reset = move |_| {
        view_state.scale.set(1.0);
        view_state.offset_x.set(0.0);
        view_state.offset_y.set(0.0);
    };

    let to_world = move |canvas: &web_sys::HtmlCanvasElement, client_x: f64, client_y: f64| {
        let rect = canvas.get_bounding_client_rect();
        let x = client_x - rect.left() - rect.width() / 2.0 - view_state.offset_x.get();
        let y = client_y - rect.top() - rect.height() / 2.0 - view_state.offset_y.get();
        (x / view_state.scale.get(), y / view_state.scale.get())
    };

    view! {
        <section class="relationship-map" data-testid="relationship-map">
            <div class="content-section-header">
                <h2>
                    <crate::components::icons::Icon kind="graph" />
                    {" "}
                    {move || tr(title_key)}
                </h2>
                <div class="map-controls" role="group" aria-label=move || tr("map.controls")>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="map-zoom-in"
                        aria-label=move || tr("map.zoom_in")
                        on:click=move |_| zoom(MAP_ZOOM_STEP)
                    >
                        "+"
                    </button>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="map-zoom-out"
                        aria-label=move || tr("map.zoom_out")
                        on:click=move |_| zoom(1.0 / MAP_ZOOM_STEP)
                    >
                        "−"
                    </button>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="map-reset"
                        on:click=reset
                    >
                        {move || tr("map.reset")}
                    </button>
                </div>
            </div>
            <p class="hint">{move || tr("map.hint")}</p>
            <Show when=move || truncated fallback=|| view! { <></> }>
                <p class="hint" data-testid="map-truncated">{move || tr("map.truncated")}</p>
            </Show>
            <canvas
                node_ref=canvas_ref
                class="map-canvas"
                data-testid="map-canvas"
                tabindex="0"
                role="img"
                aria-label=move || tr("map.canvas_label")
                on:pointerdown=move |ev: leptos::ev::PointerEvent| {
                    pointers.update_value(|active| {
                        active.push((ev.pointer_id(), ev.client_x() as f64, ev.client_y() as f64));
                    });
                    drag_moved.set_value(false);
                    if pointers.get_value().len() == 2 {
                        let active = pointers.get_value();
                        let dx = active[0].1 - active[1].1;
                        let dy = active[0].2 - active[1].2;
                        pinch_distance.set_value(Some((dx * dx + dy * dy).sqrt()));
                    }
                }
                on:pointermove=move |ev: leptos::ev::PointerEvent| {
                    let mut delta: Option<(f64, f64)> = None;
                    pointers.update_value(|active| {
                        if let Some(entry) = active.iter_mut().find(|(id, _, _)| *id == ev.pointer_id()) {
                            delta = Some((ev.client_x() as f64 - entry.1, ev.client_y() as f64 - entry.2));
                            entry.1 = ev.client_x() as f64;
                            entry.2 = ev.client_y() as f64;
                        }
                    });
                    let active = pointers.get_value();
                    if active.len() == 2 {
                        let dx = active[0].1 - active[1].1;
                        let dy = active[0].2 - active[1].2;
                        let distance = (dx * dx + dy * dy).sqrt();
                        if let Some(previous) = pinch_distance.get_value()
                            && previous > 0.0
                        {
                            zoom(distance / previous);
                        }
                        pinch_distance.set_value(Some(distance));
                        drag_moved.set_value(true);
                    } else if let Some((dx, dy)) = delta
                        && (dx.abs() > 2.0 || dy.abs() > 2.0)
                    {
                        drag_moved.set_value(true);
                        view_state.offset_x.update(|value| *value += dx);
                        view_state.offset_y.update(|value| *value += dy);
                    }
                }
                on:pointerup=move |ev: leptos::ev::PointerEvent| {
                    pointers.update_value(|active| active.retain(|(id, _, _)| *id != ev.pointer_id()));
                    pinch_distance.set_value(None);
                    if !drag_moved.get_value()
                        && let Some(canvas) = canvas_ref.get()
                    {
                        let point = to_world(&canvas, ev.client_x() as f64, ev.client_y() as f64);
                        if let Some(index) = hit_test(&positions.get_value(), point) {
                            view_state.selected.set(Some(index));
                        }
                    }
                }
                on:pointercancel=move |ev: leptos::ev::PointerEvent| {
                    pointers.update_value(|active| active.retain(|(id, _, _)| *id != ev.pointer_id()));
                    pinch_distance.set_value(None);
                }
                on:wheel=move |ev: leptos::ev::WheelEvent| {
                    // Ctrl+wheel zooms; plain wheel scrolls the page.
                    if ev.ctrl_key() {
                        ev.prevent_default();
                        zoom(if ev.delta_y() < 0.0 { MAP_ZOOM_STEP } else { 1.0 / MAP_ZOOM_STEP });
                    }
                }
                on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                    let count = nodes.get_value().len();
                    if count == 0 {
                        return;
                    }
                    let current = view_state.selected.get().unwrap_or(0);
                    match ev.key().as_str() {
                        "ArrowRight" | "ArrowDown" => {
                            ev.prevent_default();
                            view_state.selected.set(Some((current + 1) % count));
                        }
                        "ArrowLeft" | "ArrowUp" => {
                            ev.prevent_default();
                            view_state.selected.set(Some((current + count - 1) % count));
                        }
                        "+" | "=" => zoom(MAP_ZOOM_STEP),
                        "-" => zoom(1.0 / MAP_ZOOM_STEP),
                        "0" => {
                            view_state.scale.set(1.0);
                            view_state.offset_x.set(0.0);
                            view_state.offset_y.set(0.0);
                        }
                        "Enter" => {
                            if let Some(href) = nodes
                                .get_value()
                                .get(current)
                                .and_then(|node| node.href.clone())
                                && let Some(window) = web_sys::window()
                            {
                                let _ = window.location().set_href(&href);
                            }
                        }
                        _ => {}
                    }
                }
            ></canvas>
            <ul class="map-legend" aria-label=move || tr("map.legend")>
                {["content", "library", "person", "post", "live", "debate", "contribution"]
                    .into_iter()
                    .map(|kind| {
                        view! {
                            <li>
                                <span class=format!("map-legend-swatch map-kind-{kind}") aria-hidden="true"></span>
                                {move || tr(kind_label_key(kind))}
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
            {move || {
                let all = nodes.get_value();
                view_state
                    .selected
                    .get()
                    .and_then(|index| all.get(index).cloned())
                    .map(|node| {
                        let href = node.href.clone();
                        view! {
                            <p class="map-selected" role="status" data-testid="map-selected">
                                <strong dir="auto">{node.label.clone()}</strong>
                                {" · "}
                                {move || tr(kind_label_key(&node.kind))}
                                {href.map(|href| {
                                    view! {
                                        {" "}
                                        <a class="btn btn-small" href=href data-testid="map-selected-open">
                                            {move || tr("map.open")}
                                        </a>
                                    }
                                })}
                            </p>
                        }
                    })
            }}
            <h3 class="visually-hidden">{move || tr("map.list_title")}</h3>
            <ul class="map-node-list" data-testid="map-node-list">
                {move || {
                    nodes
                        .get_value()
                        .into_iter()
                        .enumerate()
                        .map(|(index, node)| {
                            let href = node.href.clone();
                            view! {
                                <li>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        class:active=move || view_state.selected.get() == Some(index)
                                        aria-pressed=move || {
                                            (view_state.selected.get() == Some(index)).to_string()
                                        }
                                        on:click=move |_| view_state.selected.set(Some(index))
                                    >
                                        <span dir="auto">{node.label.clone()}</span>
                                        {" · "}
                                        {move || tr(kind_label_key(&node.kind))}
                                    </button>
                                    {href.map(|href| {
                                        view! {
                                            <a class="btn btn-small" href=href>
                                                {move || tr("map.open")}
                                            </a>
                                        }
                                    })}
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
        </section>
    }
}

#[cfg(target_arch = "wasm32")]
fn draw_map(
    canvas: &web_sys::HtmlCanvasElement,
    nodes: &[MapNode],
    positions: &[(f64, f64)],
    view_state: ViewState,
) {
    use wasm_bindgen::JsCast;
    let Some(context) = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|context| context.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
    else {
        return;
    };
    // Responsive + HiDPI: backing store follows CSS size × DPR.
    let css_width = canvas.client_width().max(1) as f64;
    let css_height = canvas.client_height().max(1) as f64;
    let dpr = web_sys::window()
        .map(|window| window.device_pixel_ratio())
        .unwrap_or(1.0)
        .clamp(1.0, 3.0);
    let width = (css_width * dpr) as u32;
    let height = (css_height * dpr) as u32;
    if canvas.width() != width || canvas.height() != height {
        canvas.set_width(width);
        canvas.set_height(height);
    }
    let dark = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.document_element())
        .and_then(|element| element.get_attribute("data-theme"))
        .is_some_and(|theme| theme == "dark");
    let (bg, text, muted, edge) = if dark {
        (MAP_DARK_BG, MAP_DARK_TEXT, MAP_DARK_MUTED, MAP_DARK_EDGE)
    } else {
        (
            MAP_LIGHT_BG,
            MAP_LIGHT_TEXT,
            MAP_LIGHT_MUTED,
            MAP_LIGHT_EDGE,
        )
    };
    context.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0).ok();
    context.set_fill_style_str(bg);
    context.fill_rect(0.0, 0.0, css_width, css_height);
    let scale = view_state.scale.get_untracked();
    let origin_x = css_width / 2.0 + view_state.offset_x.get_untracked();
    let origin_y = css_height / 2.0 + view_state.offset_y.get_untracked();
    let to_screen = |(x, y): (f64, f64)| (origin_x + x * scale, origin_y + y * scale);

    // Edges from the centre node to every related node.
    if let Some(centre) = positions.first() {
        let (cx, cy) = to_screen(*centre);
        context.set_stroke_style_str(edge);
        context.set_line_width(1.5);
        for position in positions.iter().skip(1) {
            let (x, y) = to_screen(*position);
            context.begin_path();
            context.move_to(cx, cy);
            context.line_to(x, y);
            context.stroke();
        }
    }

    // Time-based pulse ring on the centre node (phase from the
    // clock, so frame-rate variation cannot speed it up).
    let now = js_sys::Date::now();
    let phase = (now % MAP_PULSE_PERIOD_MS) / MAP_PULSE_PERIOD_MS;
    let selected = view_state.selected.get_untracked();

    for (index, node) in nodes.iter().enumerate() {
        let Some(position) = positions.get(index) else {
            continue;
        };
        let (x, y) = to_screen(*position);
        let radius = if index == 0 {
            MAP_CENTER_RADIUS_PX
        } else {
            MAP_NODE_RADIUS_PX
        } * scale.max(0.6);
        if index == 0 {
            context.begin_path();
            context
                .arc(
                    x,
                    y,
                    radius + 6.0 + phase * 10.0,
                    0.0,
                    std::f64::consts::TAU,
                )
                .ok();
            context.set_stroke_style_str(MAP_ACCENT);
            context.set_global_alpha(0.55 * (1.0 - phase));
            context.set_line_width(2.0);
            context.stroke();
            context.set_global_alpha(1.0);
        }
        let fill = match node.kind.as_str() {
            "live" => MAP_LIVE,
            "library" => text,
            "person" => muted,
            _ => MAP_ACCENT,
        };
        context.set_fill_style_str(fill);
        context.set_stroke_style_str(if selected == Some(index) {
            MAP_ACCENT
        } else {
            edge
        });
        context.set_line_width(if selected == Some(index) { 3.0 } else { 1.5 });
        context.begin_path();
        match node.kind.as_str() {
            "library" => {
                context.rect(x - radius, y - radius * 0.75, radius * 2.0, radius * 1.5);
            }
            "post" | "debate" | "contribution" => {
                context.move_to(x, y - radius);
                context.line_to(x + radius, y);
                context.line_to(x, y + radius);
                context.line_to(x - radius, y);
                context.close_path();
            }
            _ => {
                context.arc(x, y, radius, 0.0, std::f64::consts::TAU).ok();
            }
        }
        context.fill();
        context.stroke();
        // Label under the node, truncated to keep the map legible.
        let label: String = node.label.chars().take(24).collect();
        context.set_fill_style_str(text);
        context.set_font("12px sans-serif");
        context.set_text_align("center");
        context.fill_text(&label, x, y + radius + 16.0).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_centres_first_node_and_rings_the_rest() {
        assert!(layout_positions(0).is_empty());
        assert_eq!(layout_positions(1), vec![(0.0, 0.0)]);
        let positions = layout_positions(20);
        assert_eq!(positions.len(), 20);
        assert_eq!(positions[0], (0.0, 0.0));
        // No two nodes share a position.
        for (i, a) in positions.iter().enumerate() {
            for b in positions.iter().skip(i + 1) {
                assert!((a.0 - b.0).abs() > 1.0 || (a.1 - b.1).abs() > 1.0);
            }
        }
    }

    #[test]
    fn hit_test_finds_centre_and_ring_nodes() {
        let positions = layout_positions(5);
        assert_eq!(hit_test(&positions, (0.0, 0.0)), Some(0));
        assert_eq!(hit_test(&positions, positions[3]), Some(3));
        assert_eq!(hit_test(&positions, (10_000.0, 10_000.0)), None);
    }
}
