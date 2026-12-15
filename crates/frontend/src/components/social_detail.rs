//! Shared building blocks for the Phase UI-5 detail domains
//! (live sessions, debates, contributions): associated-content
//! navigation, the association picker used by create forms,
//! list/detail state blocks, filter tabs, a two-step destructive
//! confirm, and the reactive admin signal.
//!
//! Authorization stays the server's. These components only render
//! what the API returned and surface localized errors; ownership
//! and role signals are reactive derivations (the session may
//! resolve after a record loads — sampling it once at mount was
//! the UI-4 bug).

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{ApiError, list_files_all, list_libraries, url_encode, use_session};
use crate::i18n::tr;

/// Destination for an associated node: libraries have their own
/// home; files and folders open the content page, which re-checks
/// read access server-side. Unknown kinds get no link rather than
/// a guessed destination.
pub fn associated_href(node_kind: &str, node_id: &str) -> Option<String> {
    match node_kind {
        "library" => Some(format!("/libraries/{}", url_encode(node_id))),
        "file" | "folder" => Some(format!("/content/{}", url_encode(node_id))),
        _ => None,
    }
}

/// Localized label key for an associated-content link.
pub fn associated_label_key(node_kind: &str) -> &'static str {
    match node_kind {
        "library" => "social.associated_library",
        "folder" => "social.associated_folder",
        _ => "social.associated_file",
    }
}

/// Link to the content a live session / debate / contribution is
/// associated with. The DTOs carry only `node_kind` + `node_id`
/// (no name — documented thin-DTO gap), so the link is labelled
/// by kind and the destination page shows the real identity.
#[component]
pub fn AssociatedLink(node_kind: String, node_id: String) -> impl IntoView {
    let label_key = associated_label_key(&node_kind);
    match associated_href(&node_kind, &node_id) {
        Some(href) => view! {
            <a class="btn btn-small" data-testid="associated-content-link" href=href>
                {move || tr(label_key)}
            </a>
        }
        .into_any(),
        None => ().into_any(),
    }
}

/// Reactive admin signal from the session (role resolves
/// asynchronously; never sample it once at mount).
pub fn admin_signal() -> Signal<bool> {
    let session = use_session();
    Signal::derive(move || {
        session
            .get()
            .is_some_and(|user| user.role.eq_ignore_ascii_case("admin"))
    })
}

/// Loading / error-with-retry / empty states for a list surface
/// (plan §7: every list has all three).
#[component]
pub fn ListStates(
    loading: RwSignal<bool>,
    error: RwSignal<Option<ApiError>>,
    is_empty: Signal<bool>,
    empty_key: &'static str,
    #[prop(into)] on_retry: Callback<()>,
) -> impl IntoView {
    view! {
        <Show when=move || loading.get() fallback=|| view! { <></> }>
            <p class="hint" role="status">{move || tr("common.loading")}</p>
        </Show>
        <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
            <div class="list-error">
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
                <button type="button" class="btn btn-small" on:click=move |_| on_retry.run(())>
                    {move || tr("common.retry")}
                </button>
            </div>
        </Show>
        <Show
            when=move || !loading.get() && error.get().is_none() && is_empty.get()
            fallback=|| view! { <></> }
        >
            <div class="empty-state-card" data-testid="list-empty">
                <p>{move || tr(empty_key)}</p>
            </div>
        </Show>
    }
}

/// Loading / error-with-retry states for a detail surface. An
/// invisible record answers `not_found` and renders exactly that
/// localized error with no metadata — the permission-denied state
/// is honest, never a guessed explanation.
#[component]
pub fn DetailStates(
    loading: RwSignal<bool>,
    error: RwSignal<Option<ApiError>>,
    has_record: Signal<bool>,
    error_test_id: &'static str,
    #[prop(into)] on_retry: Callback<()>,
) -> impl IntoView {
    view! {
        <Show
            when=move || loading.get() && !has_record.get()
            fallback=|| view! { <></> }
        >
            <p class="hint" role="status">{move || tr("common.loading")}</p>
        </Show>
        <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
            <div class="list-error" data-testid=error_test_id>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
                <button type="button" class="btn btn-small" on:click=move |_| on_retry.run(())>
                    {move || tr("common.retry")}
                </button>
            </div>
        </Show>
    }
}

/// One filter tab: (value, label key).
pub type FilterOption = (&'static str, &'static str);

/// Status/kind filter tabs shared by the three listing pages.
/// Selecting a tab updates `value` and notifies the owner, which
/// reloads from the server (filters are backend query params,
/// never client-side hiding).
#[component]
pub fn FilterTabs(
    options: Vec<FilterOption>,
    value: RwSignal<String>,
    test_prefix: &'static str,
    #[prop(into)] on_change: Callback<String>,
) -> impl IntoView {
    view! {
        <div class="feed-tabs" role="tablist">
            <For each=move || options.clone() key=|option| option.0 let:option>
                {
                    let option_value = option.0.to_string();
                    let click_value = option_value.clone();
                    let label_key = option.1;
                    view! {
                        <button
                            type="button"
                            class="feed-tab"
                            class:active=move || value.get() == option_value
                            data-testid=format!("{test_prefix}-{}", option.0)
                            aria-pressed=move || {
                                (value.get() == option.0).to_string()
                            }
                            on:click=move |_| {
                                value.set(click_value.clone());
                                on_change.run(click_value.clone());
                            }
                        >
                            {move || tr(label_key)}
                        </button>
                    }
                }
            </For>
        </div>
    }
}

/// Two-step destructive action: first click arms the confirm,
/// second runs it. The owner owns pending/error state; this
/// control only prevents accidental single-click destruction.
#[component]
pub fn ConfirmButton(
    label_key: &'static str,
    test_id: &'static str,
    disabled: Signal<bool>,
    #[prop(into)] on_confirm: Callback<()>,
) -> impl IntoView {
    let confirming: RwSignal<bool> = RwSignal::new(false);
    view! {
        <span class="confirm-button-wrap">
            <Show when=move || !confirming.get() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn btn-small btn-danger"
                    data-testid=test_id
                    disabled=move || disabled.get()
                    on:click=move |_| confirming.set(true)
                >
                    {move || tr(label_key)}
                </button>
            </Show>
            <Show when=move || confirming.get() fallback=|| view! { <></> }>
                <span class="comment-delete-confirm">
                    <span>{move || tr("social.confirm_delete")}</span>
                    <button
                        type="button"
                        class="btn btn-small btn-danger"
                        data-testid=format!("{test_id}-confirm")
                        disabled=move || disabled.get()
                        on:click=move |_| {
                            confirming.set(false);
                            on_confirm.run(());
                        }
                    >
                        {move || tr("common.delete")}
                    </button>
                    <button
                        type="button"
                        class="btn btn-small"
                        disabled=move || disabled.get()
                        on:click=move |_| confirming.set(false)
                    >
                        {move || tr("common.cancel")}
                    </button>
                </span>
            </Show>
        </span>
    }
}

/// A picked association: (node_kind, node_id, display name).
pub type PickedNode = (String, String, String);

const PICKER_MAX_PAGES: usize = 5;
const PICKER_MAX_RESULTS: usize = 20;

/// Association picker for create forms: choose a file, folder or
/// library the caller can see. Files/folders come from the
/// caller's own node listing (bounded cursor scan, like the post
/// composer picker — there is no endpoint enumerating every
/// associable node, so other users' public content is reachable
/// from its content page instead, where the association is
/// preset); libraries come from the library listing. The server
/// re-validates the association on create either way.
#[component]
pub fn NodePicker(
    selected: RwSignal<Option<PickedNode>>,
    test_prefix: &'static str,
) -> impl IntoView {
    let kind: RwSignal<String> = RwSignal::new("file".to_string());
    let query: RwSignal<String> = RwSignal::new(String::new());
    let results: RwSignal<Vec<PickedNode>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);

    let search: Callback<()> = Callback::new(move |()| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        let kind_value = kind.get();
        let needle = query.get().trim().to_lowercase();
        loading.set(true);
        error.set(None);
        spawn_local(async move {
            let outcome: Result<Vec<PickedNode>, ApiError> = if kind_value == "library" {
                list_libraries(Some(&needle), false).await.map(|libraries| {
                    libraries
                        .into_iter()
                        .take(PICKER_MAX_RESULTS)
                        .map(|library| ("library".to_string(), library.id, library.name))
                        .collect()
                })
            } else {
                let mut found: Vec<PickedNode> = Vec::new();
                let mut cursor: Option<String> = None;
                let mut failure: Option<ApiError> = None;
                for _ in 0..PICKER_MAX_PAGES {
                    match list_files_all(None, cursor.as_deref(), Some("updated_at"), Some("desc"))
                        .await
                    {
                        Ok(page) => {
                            for item in page.items {
                                let item_kind = if item.is_folder() { "folder" } else { "file" };
                                if item_kind == kind_value
                                    && (needle.is_empty()
                                        || item.name.to_lowercase().contains(&needle))
                                {
                                    found.push((
                                        item_kind.to_string(),
                                        item.id.clone(),
                                        item.name.clone(),
                                    ));
                                }
                            }
                            cursor = page.next_page_token;
                            if found.len() >= PICKER_MAX_RESULTS || cursor.is_none() {
                                break;
                            }
                        }
                        Err(err) => {
                            failure = Some(err);
                            break;
                        }
                    }
                }
                match failure {
                    Some(err) => Err(err),
                    None => {
                        found.truncate(PICKER_MAX_RESULTS);
                        Ok(found)
                    }
                }
            };
            if generation.get() != mine {
                return;
            }
            match outcome {
                Ok(found) => results.set(found),
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    search.run(());

    view! {
        <div class="node-picker" data-testid=format!("{test_prefix}-picker")>
            <label class="form-field">
                <span>{move || tr("social.associated_with")}</span>
                <select
                    data-testid=format!("{test_prefix}-picker-kind")
                    prop:value=move || kind.get()
                    on:change=move |ev| {
                        kind.set(event_target_value(&ev));
                        selected.set(None);
                        search.run(());
                    }
                >
                    <option value="file">{move || tr("search.type.file")}</option>
                    <option value="folder">{move || tr("search.type.folder")}</option>
                    <option value="library">{move || tr("search.type.library")}</option>
                </select>
            </label>
            <label class="form-field">
                <span>{move || tr("social.association_search")}</span>
                <input
                    type="search"
                    dir="auto"
                    data-testid=format!("{test_prefix}-picker-search")
                    placeholder=move || tr("social.association_search_placeholder")
                    prop:value=move || query.get()
                    on:input=move |ev| {
                        query.set(event_target_value(&ev));
                        search.run(());
                    }
                />
            </label>
            <NodePickerResults
                selected=selected
                results=results
                loading=loading
                error=error
                test_prefix=test_prefix
                on_retry=search
            />
        </div>
    }
}

/// Picker result list + selected summary (own component:
/// view-type depth).
#[component]
fn NodePickerResults(
    selected: RwSignal<Option<PickedNode>>,
    results: RwSignal<Vec<PickedNode>>,
    loading: RwSignal<bool>,
    error: RwSignal<Option<ApiError>>,
    test_prefix: &'static str,
    #[prop(into)] on_retry: Callback<()>,
) -> impl IntoView {
    view! {
        <Show when=move || loading.get() fallback=|| view! { <></> }>
            <p class="hint" role="status">{move || tr("common.loading")}</p>
        </Show>
        <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
            <div class="list-error">
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
                <button type="button" class="btn btn-small" on:click=move |_| on_retry.run(())>
                    {move || tr("common.retry")}
                </button>
            </div>
        </Show>
        <Show
            when=move || !loading.get() && error.get().is_none() && results.get().is_empty()
            fallback=|| view! { <></> }
        >
            <p class="hint">{move || tr("social.association_no_results")}</p>
        </Show>
        <ul class="composer-picker-results">
            <For
                each=move || results.get()
                key=|node| format!("{}-{}", node.0, node.1)
                let:node
            >
                {
                    let candidate = node.clone();
                    let candidate_id = node.1.clone();
                    view! {
                        <li>
                            <button
                                type="button"
                                class="composer-picker-item"
                                class:active=move || {
                                    selected
                                        .get()
                                        .is_some_and(|picked| picked.1 == candidate_id)
                                }
                                data-testid=format!("{test_prefix}-picker-option")
                                aria-pressed=move || {
                                    selected
                                        .get()
                                        .is_some_and(|picked| picked.1 == node.1)
                                        .to_string()
                                }
                                on:click=move |_| selected.set(Some(candidate.clone()))
                            >
                                <span dir="auto">{node.2.clone()}</span>
                            </button>
                        </li>
                    }
                }
            </For>
        </ul>
        <Show when=move || selected.get().is_some() fallback=|| view! { <></> }>
            <p class="feed-meta" data-testid=format!("{test_prefix}-picker-selected")>
                {move || {
                    selected
                        .get()
                        .map(|picked| picked.2)
                        .unwrap_or_default()
                }}
            </p>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn associated_href_routes_each_kind() {
        assert_eq!(
            associated_href("file", "abc").as_deref(),
            Some("/content/abc")
        );
        assert_eq!(
            associated_href("folder", "abc").as_deref(),
            Some("/content/abc")
        );
        assert_eq!(
            associated_href("library", "abc").as_deref(),
            Some("/libraries/abc")
        );
        assert_eq!(associated_href("bogus", "abc"), None);
        assert_eq!(associated_label_key("library"), "social.associated_library");
        assert_eq!(associated_label_key("bogus"), "social.associated_file");
    }
}
