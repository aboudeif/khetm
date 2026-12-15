//! Reusable contribution UI (Phase UI-5): the card used by the
//! contributions listing, content pages and library home, and
//! the create/edit form shared by all three surfaces.
//!
//! Provenance rules (plan §5.8/§7.5): the contributor is never
//! presented as the owner of the original work, the declared
//! original author and source note render exactly as returned,
//! and nothing here implies that contributing (or attaching a
//! file) proves copyright ownership. Kind/association/attachment
//! are fixed at creation by the backend PATCH contract, so the
//! edit form carries title/body/provenance only.

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionItem, create_contribution, list_files_all, update_contribution,
    url_encode,
};
use crate::components::content_social::contribution_kind_key;
use crate::components::social::{AttachmentPreview, PersonIdentity};
use crate::components::social_detail::{AssociatedLink, NodePicker, PickedNode};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_params};

/// Contribution kinds, mirroring the backend `CONTRIBUTION_KINDS`.
pub const CONTRIBUTION_KINDS: [&str; 7] = [
    "source",
    "correction",
    "translation",
    "supporting_document",
    "updated_version",
    "research_note",
    "other",
];

/// One contribution card: kind, title (linking to the detail
/// page), body excerpt, contributor identity, declared original
/// author, source note, attachment preview and the associated
/// content link.
#[component]
pub fn ContributionCard(item: ContributionItem) -> impl IntoView {
    let kind_key = contribution_kind_key(&item.kind);
    let detail_href = format!("/contributions/{}", url_encode(&item.id));
    let original_author = item.original_author.clone();
    let attachment = item.attachment.clone();
    view! {
        <article class="feed-card" data-testid="contribution-card">
            <p class="feed-card-title">
                <span class="contribution-chip">{move || tr(kind_key)}</span>
                <a href=detail_href dir="auto" data-testid="contribution-open">
                    {item.title.clone()}
                </a>
            </p>
            {(!item.body.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.body.clone()}</p>
            })}
            <p class="feed-meta">
                <PersonIdentity
                    user_id=item.author_id.clone()
                    name=item.author_name.clone()
                />
                {" · "}
                <time title=format_datetime_ms(item.created_at)>
                    {format_relative_now_ms(item.created_at)}
                </time>
            </p>
            {(!original_author.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">
                    {move || tr_params(
                        "contributions.original_author",
                        &[("name", original_author.as_str())],
                    )}
                </p>
            })}
            {(!item.source_note.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.source_note.clone()}</p>
            })}
            {attachment.map(|attachment| view! {
                <AttachmentPreview attachment=attachment />
            })}
            <div class="feed-card-actions">
                <AssociatedLink
                    node_kind=item.node_kind.clone()
                    node_id=item.node_id.clone()
                />
            </div>
        </article>
    }
}

/// What the form edits: a new contribution (optionally with a
/// preset association from a content/library page) or an
/// existing one.
#[derive(Clone)]
pub enum ContributionFormMode {
    Create { preset: Option<PickedNode> },
    Edit { item: Box<ContributionItem> },
}

/// Create/edit contribution form. `on_saved` receives the
/// server-returned record so owners reload from the server
/// response, never from optimistic local state.
#[component]
pub fn ContributionForm(
    mode: ContributionFormMode,
    test_prefix: &'static str,
    #[prop(into)] on_saved: Callback<ContributionItem>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let editing_id: Option<String> = match &mode {
        ContributionFormMode::Edit { item } => Some(item.id.clone()),
        ContributionFormMode::Create { .. } => None,
    };
    let preset: Option<PickedNode> = match &mode {
        ContributionFormMode::Create { preset } => preset.clone(),
        ContributionFormMode::Edit { .. } => None,
    };
    let (initial_kind, initial_title, initial_body, initial_author, initial_source) = match &mode {
        ContributionFormMode::Edit { item } => (
            item.kind.clone(),
            item.title.clone(),
            item.body.clone(),
            item.original_author.clone(),
            item.source_note.clone(),
        ),
        ContributionFormMode::Create { .. } => (
            "source".to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ),
    };
    let kind: RwSignal<String> = RwSignal::new(initial_kind);
    let title: RwSignal<String> = RwSignal::new(initial_title);
    let body: RwSignal<String> = RwSignal::new(initial_body);
    let original_author: RwSignal<String> = RwSignal::new(initial_author);
    let source_note: RwSignal<String> = RwSignal::new(initial_source);
    let association: RwSignal<Option<PickedNode>> = RwSignal::new(preset.clone());
    let attachment: RwSignal<Option<PickedNode>> = RwSignal::new(None);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let is_edit = editing_id.is_some();
    let has_preset = preset.is_some();

    let submit = Callback::new(move |()| {
        if pending.get() || title.get().trim().is_empty() {
            return;
        }
        if !is_edit && association.get().is_none() {
            return;
        }
        pending.set(true);
        error.set(None);
        let editing_id = editing_id.clone();
        spawn_local(async move {
            let result = match &editing_id {
                Some(id) => {
                    update_contribution(
                        id,
                        title.get().trim(),
                        body.get().trim(),
                        original_author.get().trim(),
                        source_note.get().trim(),
                    )
                    .await
                }
                None => {
                    let (node_kind, node_id, _) = association.get().unwrap_or_default();
                    create_contribution(
                        &kind.get(),
                        title.get().trim(),
                        body.get().trim(),
                        &node_kind,
                        &node_id,
                        attachment.get().as_ref().map(|picked| picked.1.as_str()),
                        original_author.get().trim(),
                        source_note.get().trim(),
                    )
                    .await
                }
            };
            match result {
                Ok(saved) => on_saved.run(saved),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });

    view! {
        <div class="social-form feed-card" data-testid=format!("{test_prefix}-form")>
            <p class="feed-meta">{move || tr("contributions.ownership_note")}</p>
            <Show when=move || !is_edit fallback=|| view! { <></> }>
                <label class="form-field">
                    <span>{move || tr("contributions.kind_label")}</span>
                    <select
                        data-testid=format!("{test_prefix}-kind")
                        prop:value=move || kind.get()
                        on:change=move |ev| kind.set(event_target_value(&ev))
                    >
                        <For
                            each=move || CONTRIBUTION_KINDS.to_vec()
                            key=|kind| *kind
                            let:option_kind
                        >
                            <option value=option_kind>
                                {move || tr(contribution_kind_key(option_kind))}
                            </option>
                        </For>
                    </select>
                </label>
                <Show when=move || !has_preset fallback=|| view! { <></> }>
                    <NodePicker selected=association test_prefix=test_prefix />
                </Show>
                <AttachmentPicker selected=attachment test_prefix=test_prefix />
            </Show>
            <label class="form-field">
                <span>{move || tr("content.entry_title")}</span>
                <input
                    type="text"
                    dir="auto"
                    data-testid=format!("{test_prefix}-title")
                    prop:value=move || title.get()
                    on:input=move |ev| title.set(event_target_value(&ev))
                />
            </label>
            <label class="form-field">
                <span>{move || tr("contributions.body_label")}</span>
                <textarea
                    rows="4"
                    dir="auto"
                    data-testid=format!("{test_prefix}-body")
                    prop:value=move || body.get()
                    on:input=move |ev| body.set(event_target_value(&ev))
                ></textarea>
            </label>
            <label class="form-field">
                <span>{move || tr("rights.original_author")}</span>
                <input
                    type="text"
                    dir="auto"
                    data-testid=format!("{test_prefix}-original-author")
                    prop:value=move || original_author.get()
                    on:input=move |ev| original_author.set(event_target_value(&ev))
                />
            </label>
            <label class="form-field">
                <span>{move || tr("contributions.source_note_label")}</span>
                <input
                    type="text"
                    dir="auto"
                    data-testid=format!("{test_prefix}-source-note")
                    prop:value=move || source_note.get()
                    on:input=move |ev| source_note.set(event_target_value(&ev))
                />
            </label>
            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid=format!("{test_prefix}-submit")
                    disabled=move || {
                        pending.get()
                            || title.get().trim().is_empty()
                            || (!is_edit && association.get().is_none())
                    }
                    on:click=move |_| submit.run(())
                >
                    {move || {
                        tr(if is_edit {
                            "common.save"
                        } else {
                            "contributions.create_submit"
                        })
                    }}
                </button>
                <button
                    type="button"
                    class="btn btn-small"
                    disabled=move || pending.get()
                    on:click=move |_| on_cancel.run(())
                >
                    {move || tr("common.cancel")}
                </button>
            </div>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </div>
    }
}

/// Optional attachment picker: one of the caller's own files
/// (the backend also accepts Public files, but no endpoint
/// enumerates attachable public files — documented gap; the
/// server validates ownership/sharing on create regardless).
#[component]
fn AttachmentPicker(
    selected: RwSignal<Option<PickedNode>>,
    test_prefix: &'static str,
) -> impl IntoView {
    let query: RwSignal<String> = RwSignal::new(String::new());
    let results: RwSignal<Vec<PickedNode>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);
    let search: Callback<()> = Callback::new(move |()| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        let needle = query.get().trim().to_lowercase();
        loading.set(true);
        error.set(None);
        spawn_local(async move {
            let mut found: Vec<PickedNode> = Vec::new();
            let mut cursor: Option<String> = None;
            let mut failure: Option<ApiError> = None;
            for _ in 0..5 {
                match list_files_all(None, cursor.as_deref(), Some("updated_at"), Some("desc"))
                    .await
                {
                    Ok(page) => {
                        for item in page.items {
                            if !item.is_folder()
                                && (needle.is_empty() || item.name.to_lowercase().contains(&needle))
                            {
                                found.push(("file".to_string(), item.id.clone(), item.name));
                            }
                        }
                        cursor = page.next_page_token;
                        if found.len() >= 20 || cursor.is_none() {
                            break;
                        }
                    }
                    Err(err) => {
                        failure = Some(err);
                        break;
                    }
                }
            }
            if generation.get() != mine {
                return;
            }
            found.truncate(20);
            results.set(found);
            error.set(failure);
            loading.set(false);
        });
    });
    search.run(());
    view! {
        <div class="node-picker">
            <label class="form-field">
                <span>{move || tr("contributions.attachment_label")}</span>
                <input
                    type="search"
                    dir="auto"
                    data-testid=format!("{test_prefix}-attachment-search")
                    placeholder=move || tr("post.attach_search_placeholder")
                    prop:value=move || query.get()
                    on:input=move |ev| {
                        query.set(event_target_value(&ev));
                        search.run(());
                    }
                />
            </label>
            <p class="feed-meta">{move || tr("contributions.attachment_hint")}</p>
            <Show when=move || loading.get() fallback=|| view! { <></> }>
                <p class="hint" role="status">{move || tr("common.loading")}</p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <div class="list-error">
                    <p class="error" role="alert">
                        {move || error.get().map(|err| err.message()).unwrap_or_default()}
                    </p>
                    <button
                        type="button"
                        class="btn btn-small"
                        on:click=move |_| search.run(())
                    >
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            <ul class="composer-picker-results">
                <For
                    each=move || results.get()
                    key=|node| node.1.clone()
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
                                    data-testid=format!("{test_prefix}-attachment-option")
                                    on:click=move |_| {
                                        let current = selected.get();
                                        if current
                                            .is_some_and(|picked| picked.1 == candidate.1)
                                        {
                                            selected.set(None);
                                        } else {
                                            selected.set(Some(candidate.clone()));
                                        }
                                    }
                                >
                                    <span dir="auto">{node.2.clone()}</span>
                                </button>
                            </li>
                        }
                    }
                </For>
            </ul>
        </div>
    }
}
