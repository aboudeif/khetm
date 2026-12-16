//! Contributions (`/contributions`, `/contributions/:id`) —
//! Phase UI-5.
//!
//! Listing with backend kind filters and a create form; detail
//! with contributor + declared original author + source note
//! provenance, attachment, associated content, the associated
//! node's distribution-rights declaration (display for every
//! reader, edit only for the node owner/admin — the UI-4
//! `RightsSection` pattern), and author/admin edit/delete.
//!
//! A contribution never transfers ownership of the original and
//! never proves copyright; the page says so plainly.

use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionItem, delete_contribution, get_contribution, get_file,
    list_contributions_page, use_session,
};
use crate::components::content_social::contribution_kind_key;
use crate::components::contributions::{
    CONTRIBUTION_KINDS, ContributionCard, ContributionForm, ContributionFormMode,
};
use crate::components::icons::Icon;
use crate::components::share_dialog::RightsSection;
use crate::components::social::{AttachmentPreview, PersonIdentity, ReportButton};
use crate::components::social_detail::{
    AssociatedLink, ConfirmButton, DetailStates, FilterTabs, ListStates, admin_signal,
};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_params};

/// Contributions listing (`/contributions`).
#[component]
pub fn ContributionsPage() -> impl IntoView {
    let items: RwSignal<Vec<ContributionItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let kind: RwSignal<String> = RwSignal::new("all".to_string());
    let creating: RwSignal<bool> = RwSignal::new(false);
    let generation: RwSignal<u64> = RwSignal::new(0);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let session = use_session();
    let resolved = crate::api::use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());

    let load: Callback<bool> = Callback::new(move |append: bool| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        let filter_value = kind.get();
        let token = if append { next_token.get() } else { None };
        loading.set(true);
        spawn_local(async move {
            let filter = (filter_value != "all").then_some(filter_value.as_str());
            let result = list_contributions_page(filter, None, None, token.as_deref()).await;
            if generation.get() != mine {
                return;
            }
            match result {
                Ok(page) => {
                    error.set(None);
                    has_more.set(page.next_page_token.is_some());
                    next_token.set(page.next_page_token);
                    if append {
                        items.update(|current| {
                            for item in page.items {
                                if !current.iter().any(|seen| seen.id == item.id) {
                                    current.push(item);
                                }
                            }
                        });
                    } else {
                        items.set(page.items);
                    }
                    has_items.set(!items.get().is_empty());
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(false);
    let reload: Callback<()> = Callback::new(move |()| load.run(false));

    let filters: Vec<(&'static str, &'static str)> = std::iter::once(("all", "feed.category.all"))
        .chain(
            CONTRIBUTION_KINDS
                .into_iter()
                .map(|kind| (kind, contribution_kind_key(kind))),
        )
        .collect();

    view! {
        <section class="social-list-page" data-testid="contributions-page">
            <div class="page-header-row">
                <div class="page-header-title">
                    <span class="page-title-icon" aria-hidden="true">
                        <Icon kind="heart" />
                    </span>
                    <div>
                        <h1>{move || tr("contributions.title")}</h1>
                        <p class="page-subtitle">
                            {move || tr("contributions.subtitle")}
                        </p>
                    </div>
                </div>
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="contribution-create-open"
                    disabled=move || anonymous.get()
                    title=move || if anonymous.get() { tr("auth.sign_in_to_contribute") } else { String::new() }
                    aria-expanded=move || creating.get().to_string()
                    on:click=move |_| creating.update(|open| *open = !*open)
                >
                    {move || tr("contributions.create")}
                </button>
            </div>
            <Show when=move || creating.get() fallback=|| view! { <></> }>
                <ContributionForm
                    mode=ContributionFormMode::Create { preset: None }
                    test_prefix="contribution-create"
                    on_saved=Callback::new(move |_: ContributionItem| {
                        creating.set(false);
                        load.run(false);
                    })
                    on_cancel=Callback::new(move |()| creating.set(false))
                />
            </Show>
            <FilterTabs
                options=filters
                value=kind
                test_prefix="contribution-filter"
                on_change=Callback::new(move |_| load.run(false))
            />
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="contributions.empty"
                on_retry=reload
            />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <crate::components::states::SignInPrompt message_key="auth.sign_in_to_contribute" />
            </Show>
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <ContributionCard item=item />
                </For>
            </div>
            <crate::components::states::LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="contributions-load-more"
            />
        </section>
    }
}

/// Contribution detail (`/contributions/:id`).
#[component]
pub fn ContributionDetailPage() -> impl IntoView {
    let params = use_params_map();
    let contribution_id =
        Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let contribution: RwSignal<Option<ContributionItem>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);

    let load: Callback<String> = Callback::new(move |id: String| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        loading.set(true);
        spawn_local(async move {
            let result = get_contribution(&id).await;
            if generation.get() != mine {
                return;
            }
            match result {
                Ok(found) => {
                    error.set(None);
                    contribution.set(Some(found));
                }
                Err(err) => {
                    contribution.set(None);
                    error.set(Some(err));
                }
            }
            loading.set(false);
        });
    });
    Effect::new(move |_| {
        if let Some(id) = contribution_id.get()
            && contribution
                .get_untracked()
                .as_ref()
                .map(|item| item.id.as_str())
                != Some(id.as_str())
        {
            contribution.set(None);
            error.set(None);
            load.run(id);
        }
    });

    view! {
        <section class="social-detail-page" data-testid="contribution-detail-page">
            <p>
                <a class="btn btn-small" href="/contributions">
                    {move || tr("common.back")}
                </a>
            </p>
            <DetailStates
                loading=loading
                error=error
                has_record=Signal::derive(move || contribution.get().is_some())
                error_test_id="contribution-detail-error"
                on_retry=Callback::new(move |()| {
                    if let Some(id) = contribution_id.get() {
                        load.run(id);
                    }
                })
            />
            {move || {
                contribution.get().map(|item| view! {
                    <ContributionDetailBody
                        item=item
                        contribution=contribution
                    />
                })
            }}
        </section>
    }
}

#[component]
fn ContributionDetailBody(
    item: ContributionItem,
    contribution: RwSignal<Option<ContributionItem>>,
) -> impl IntoView {
    let kind_key = contribution_kind_key(&item.kind);
    let original_author = item.original_author.clone();
    let attachment = item.attachment.clone();
    let is_removed = item.status == "removed";
    view! {
        <article class="feed-card" data-testid="contribution-detail">
            <h1 class="feed-card-title">
                <span class="contribution-chip">{move || tr(kind_key)}</span>
                <strong dir="auto">{item.title.clone()}</strong>
                {is_removed.then(|| view! {
                    <span class="feed-kind-chip" data-testid="contribution-removed">
                        {move || tr("contributions.removed")}
                    </span>
                })}
            </h1>
            {(!item.body.is_empty()).then(|| view! {
                <p class="feed-post-body" dir="auto">{item.body.clone()}</p>
            })}
            <dl class="inspector-grid">
                <div>
                    <dt>{move || tr("contributions.contributor")}</dt>
                    <dd>
                        {match item.author_avatar_url.clone() {
                            Some(url) => view! {
                                <PersonIdentity
                                    user_id=item.author_id.clone()
                                    name=item.author_name.clone()
                                    avatar_url=url
                                />
                            }
                            .into_any(),
                            None => view! {
                                <PersonIdentity
                                    user_id=item.author_id.clone()
                                    name=item.author_name.clone()
                                />
                            }
                            .into_any(),
                        }}
                    </dd>
                </div>
                <div>
                    <dt>{move || tr("rights.original_author")}</dt>
                    <dd dir="auto">
                        {if original_author.is_empty() {
                            view! {
                                <span class="hint">
                                    {move || tr("contributions.original_author_unknown")}
                                </span>
                            }
                            .into_any()
                        } else {
                            view! { <span>{original_author.clone()}</span> }.into_any()
                        }}
                    </dd>
                </div>
                <div>
                    <dt>{move || tr("contributions.source_note_label")}</dt>
                    <dd dir="auto">
                        {if item.source_note.is_empty() {
                            view! {
                                <span class="hint">
                                    {move || tr("contributions.source_note_none")}
                                </span>
                            }
                            .into_any()
                        } else {
                            view! { <span>{item.source_note.clone()}</span> }.into_any()
                        }}
                    </dd>
                </div>
                <div>
                    <dt>{move || tr("contributions.created_label")}</dt>
                    <dd>
                        <time title=format_datetime_ms(item.created_at)>
                            {format_relative_now_ms(item.created_at)}
                        </time>
                        {(item.updated_at > item.created_at).then(|| view! {
                            {" · "}
                            {move || tr("post.comment_edited")}
                        })}
                    </dd>
                </div>
            </dl>
            <p class="feed-meta">{move || tr("contributions.ownership_note")}</p>
            <p class="hint">{move || tr("rights.declaration_not_proof")}</p>
            {attachment.map(|attachment| view! {
                <AttachmentPreview attachment=attachment />
            })}
            {item.version_id.clone().map(|version_id| view! {
                <p class="feed-meta" data-testid="contribution-version">
                    {move || {
                        tr_params(
                            "contributions.version_link",
                            &[("version", version_id.as_str())],
                        )
                    }}
                </p>
            })}
            <div class="feed-card-actions">
                <AssociatedLink node_kind=item.node_kind.clone() node_id=item.node_id.clone() />
                <ReportButton
                    target_kind="contribution".to_string()
                    target_id=item.id.clone()
                />
            </div>
            <ContributionActions item=item.clone() contribution=contribution />
        </article>
        <ContributionRights item=item />
    }
}

/// Author/admin edit + delete. Visibility derives reactively
/// from the returned `is_author` flag and the session role.
#[component]
fn ContributionActions(
    item: ContributionItem,
    contribution: RwSignal<Option<ContributionItem>>,
) -> impl IntoView {
    let is_admin = admin_signal();
    let is_author = item.is_author;
    let can_manage = Signal::derive(move || is_author || is_admin.get());
    let editing: RwSignal<bool> = RwSignal::new(false);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let navigate = use_navigate();
    let item_id = item.id.clone();
    let delete = Callback::new(move |()| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = item_id.clone();
        let navigate = navigate.clone();
        spawn_local(async move {
            match delete_contribution(&id).await {
                Ok(()) => navigate("/contributions", Default::default()),
                Err(err) => {
                    error.set(Some(err));
                    pending.set(false);
                }
            }
        });
    });
    view! {
        <div class="social-actions" data-testid="contribution-actions">
            <Show when=move || can_manage.get() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="contribution-edit-open"
                    aria-expanded=move || editing.get().to_string()
                    disabled=move || pending.get()
                    on:click=move |_| editing.update(|open| *open = !*open)
                >
                    {move || tr("common.edit")}
                </button>
                <ConfirmButton
                    label_key="contributions.delete"
                    test_id="contribution-delete"
                    disabled=Signal::derive(move || pending.get())
                    on_confirm=delete
                />
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || editing.get() fallback=|| view! { <></> }>
                <ContributionForm
                    mode=ContributionFormMode::Edit {
                        item: Box::new(item.clone()),
                    }
                    test_prefix="contribution-edit"
                    on_saved=Callback::new(move |updated: ContributionItem| {
                        editing.set(false);
                        contribution.set(Some(updated));
                    })
                    on_cancel=Callback::new(move |()| editing.set(false))
                />
            </Show>
        </div>
    }
}

/// Distribution-rights declaration of the associated node.
/// Rights exist for files/folders only; a library-associated
/// contribution has no declaration surface (the endpoint
/// rejects library kinds). Editability is the node owner's (or
/// an admin's) — resolved reactively from the node DTO, never
/// assumed from contribution authorship.
#[component]
fn ContributionRights(item: ContributionItem) -> impl IntoView {
    if item.node_kind == "library" {
        return ().into_any();
    }
    let session = use_session();
    let owner_id: RwSignal<Option<String>> = RwSignal::new(None);
    let node_kind = item.node_kind.clone();
    let node_id = item.node_id.clone();
    let load_id = node_id.clone();
    spawn_local(async move {
        if let Ok(node) = get_file(&load_id).await {
            owner_id.set(Some(node.owner_id));
        }
    });
    let editable = Signal::derive(move || {
        session.get().is_some_and(|user| {
            user.role.eq_ignore_ascii_case("admin")
                || owner_id.get().as_deref() == Some(user.id.as_str())
        })
    });
    view! {
        <section class="content-section feed-card" data-testid="contribution-rights">
            {move || view! {
                <RightsSection
                    node_kind=node_kind.clone()
                    node_id=node_id.clone()
                    editable=editable.get()
                />
            }}
        </section>
    }
    .into_any()
}
