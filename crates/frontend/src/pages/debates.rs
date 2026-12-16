//! Debates (`/debates`, `/debates/:id`) — Phase UI-5.
//!
//! Listing with backend status filters and a create form
//! (optional structured sides); detail with creator, status,
//! sides and their participant counts, participants/arguments,
//! join/leave (optionally on a side), argument posting with
//! one-level replies, argument/debate reactions, and
//! creator/admin edit-close-reopen-delete controls.
//!
//! A debate never grants access to its associated content;
//! visibility follows that content and invisible debates answer
//! `not_found`. Closed debates accept no joins or arguments —
//! the UI says so and the server enforces it.

use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, DebateArgumentItem, DebateItem, DebateSideItem, ReactionCountItem,
    create_debate_argument, create_debate_full, delete_debate, delete_debate_argument, get_debate,
    join_debate, leave_debate, list_debate_arguments_page, list_debates_page, set_debate_status,
    update_debate, url_encode, use_session,
};
use crate::components::content_social::debate_status_key;
use crate::components::icons::Icon;
use crate::components::social::{PersonIdentity, ReactionControl, ReportButton};
use crate::components::social_detail::{
    AssociatedLink, ConfirmButton, DetailStates, FilterTabs, ListStates, NodePicker, PickedNode,
    admin_signal,
};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_params};

const STATUS_FILTERS: [(&str, &str); 3] = [
    ("all", "feed.category.all"),
    ("open", "debates.status.open"),
    ("closed", "debates.status.closed"),
];

/// Debates listing (`/debates`).
#[component]
pub fn DebatesPage() -> impl IntoView {
    let items: RwSignal<Vec<DebateItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let status: RwSignal<String> = RwSignal::new("all".to_string());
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
        let filter_value = status.get();
        let token = if append { next_token.get() } else { None };
        loading.set(true);
        spawn_local(async move {
            let filter = (filter_value != "all").then_some(filter_value.as_str());
            let result = list_debates_page(filter, token.as_deref()).await;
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

    view! {
        <section class="social-list-page" data-testid="debates-page">
            <div class="page-header-row">
                <div class="page-header-title">
                    <span class="page-title-icon" aria-hidden="true">
                        <Icon kind="comments" />
                    </span>
                    <div>
                        <h1>{move || tr("debates.title")}</h1>
                        <p class="page-subtitle">{move || tr("debates.subtitle")}</p>
                    </div>
                </div>
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="debate-create-open"
                    disabled=move || anonymous.get()
                    title=move || if anonymous.get() { tr("auth.sign_in_to_debate") } else { String::new() }
                    aria-expanded=move || creating.get().to_string()
                    on:click=move |_| creating.update(|open| *open = !*open)
                >
                    {move || tr("content.debate_create")}
                </button>
            </div>
            <Show when=move || creating.get() fallback=|| view! { <></> }>
                <DebateCreateForm
                    on_created=Callback::new(move |_: DebateItem| {
                        creating.set(false);
                        load.run(false);
                    })
                    on_cancel=Callback::new(move |()| creating.set(false))
                />
            </Show>
            <FilterTabs
                options=STATUS_FILTERS.to_vec()
                value=status
                test_prefix="debate-filter"
                on_change=Callback::new(move |_| load.run(false))
            />
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="debates.empty"
                on_retry=reload
            />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <crate::components::states::SignInPrompt message_key="auth.sign_in_to_debate" />
            </Show>
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <DebateCard item=item />
                </For>
            </div>
            <crate::components::states::LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="debates-load-more"
            />
        </section>
    }
}

/// One debate in the listing.
#[component]
fn DebateCard(item: DebateItem) -> impl IntoView {
    let detail_href = format!("/debates/{}", url_encode(&item.id));
    let status_key = debate_status_key(&item.status);
    let participants = item.participant_count.to_string();
    let arguments = item.argument_count.to_string();
    view! {
        <article class="feed-card" data-testid="debate-card">
            <p class="feed-card-title">
                <span class="debate-chip">{move || tr(status_key)}</span>
                <a href=detail_href dir="auto" data-testid="debate-open">
                    {item.title.clone()}
                </a>
            </p>
            {(!item.description.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.description.clone()}</p>
            })}
            <p class="feed-meta">
                <PersonIdentity
                    user_id=item.creator_id.clone()
                    name=item.creator_name.clone()
                />
                {" · "}
                {move || {
                    tr_params(
                        "debates.meta",
                        &[
                            ("participants", participants.as_str()),
                            ("arguments", arguments.as_str()),
                        ],
                    )
                }}
            </p>
            <div class="feed-card-actions">
                <AssociatedLink node_kind=item.node_kind.clone() node_id=item.node_id.clone() />
            </div>
        </article>
    }
}

/// Create-debate form: association, title, description and
/// optional sides (0, or 2–6 labels — validated client-side for
/// a clear message and again by the server).
#[component]
fn DebateCreateForm(
    #[prop(into)] on_created: Callback<DebateItem>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let association: RwSignal<Option<PickedNode>> = RwSignal::new(None);
    let title: RwSignal<String> = RwSignal::new(String::new());
    let description: RwSignal<String> = RwSignal::new(String::new());
    let sides: RwSignal<Vec<String>> = RwSignal::new(Vec::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let sides_invalid = Signal::derive(move || {
        let labels: Vec<String> = sides
            .get()
            .into_iter()
            .map(|label| label.trim().to_string())
            .filter(|label| !label.is_empty())
            .collect();
        !labels.is_empty() && !(2..=6).contains(&labels.len())
    });

    let submit = Callback::new(move |()| {
        if pending.get()
            || title.get().trim().is_empty()
            || association.get().is_none()
            || sides_invalid.get()
        {
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let (node_kind, node_id, _) = association.get().unwrap_or_default();
            let labels: Vec<String> = sides
                .get()
                .into_iter()
                .map(|label| label.trim().to_string())
                .filter(|label| !label.is_empty())
                .collect();
            let result = create_debate_full(
                &node_kind,
                &node_id,
                title.get().trim(),
                description.get().trim(),
                &labels,
            )
            .await;
            match result {
                Ok(created) => on_created.run(created),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });

    view! {
        <div class="social-form feed-card" data-testid="debate-create-form">
            <NodePicker selected=association test_prefix="debate-create" />
            <label class="form-field">
                <span>{move || tr("content.entry_title")}</span>
                <input
                    type="text"
                    dir="auto"
                    data-testid="debate-create-title"
                    prop:value=move || title.get()
                    on:input=move |ev| title.set(event_target_value(&ev))
                />
            </label>
            <label class="form-field">
                <span>{move || tr("content.entry_description")}</span>
                <textarea
                    rows="2"
                    dir="auto"
                    data-testid="debate-create-description"
                    prop:value=move || description.get()
                    on:input=move |ev| description.set(event_target_value(&ev))
                ></textarea>
            </label>
            <SideInputs sides=sides />
            <Show when=move || sides_invalid.get() fallback=|| view! { <></> }>
                <p class="error" role="alert" data-testid="debate-sides-invalid">
                    {move || tr("debates.sides_hint")}
                </p>
            </Show>
            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="debate-create-submit"
                    disabled=move || {
                        pending.get()
                            || title.get().trim().is_empty()
                            || association.get().is_none()
                            || sides_invalid.get()
                    }
                    on:click=move |_| submit.run(())
                >
                    {move || tr("content.debate_create_submit")}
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

/// Dynamic side-label inputs (add up to 6, remove any).
#[component]
fn SideInputs(sides: RwSignal<Vec<String>>) -> impl IntoView {
    view! {
        <div class="debate-side-inputs">
            <p class="feed-meta">{move || tr("debates.sides_label")}</p>
            <For
                each={move || sides.get().into_iter().enumerate().collect::<Vec<_>>() }
                key=|entry| entry.0
                let:entry
            >
                {
                    let index = entry.0;
                    view! {
                        <div class="social-form-row">
                            <label class="form-field">
                                <span>
                                    {move || {
                                        tr_params(
                                            "debates.side_number",
                                            &[("number", &(index + 1).to_string())],
                                        )
                                    }}
                                </span>
                                <input
                                    type="text"
                                    dir="auto"
                                    data-testid="debate-side-input"
                                    on:input=move |ev| {
                                        let value = event_target_value(&ev);
                                        sides.update(|labels| {
                                            if let Some(label) = labels.get_mut(index) {
                                                *label = value;
                                            }
                                        });
                                    }
                                />
                            </label>
                            <button
                                type="button"
                                class="btn btn-small"
                                data-testid="debate-side-remove"
                                on:click=move |_| {
                                    sides.update(|labels| {
                                        if index < labels.len() {
                                            labels.remove(index);
                                        }
                                    })
                                }
                            >
                                {move || tr("common.delete")}
                            </button>
                        </div>
                    }
                }
            </For>
            <button
                type="button"
                class="btn btn-small"
                data-testid="debate-side-add"
                disabled={move || sides.get().len() >= 6}
                on:click=move |_| sides.update(|labels| labels.push(String::new()))
            >
                {move || tr("debates.side_add")}
            </button>
            <p class="feed-meta">{move || tr("debates.sides_hint")}</p>
        </div>
    }
}

/// Debate detail (`/debates/:id`).
#[component]
pub fn DebateDetailPage() -> impl IntoView {
    let params = use_params_map();
    let debate_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let debate: RwSignal<Option<DebateItem>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);

    let load: Callback<String> = Callback::new(move |id: String| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        loading.set(true);
        spawn_local(async move {
            let result = get_debate(&id).await;
            if generation.get() != mine {
                return;
            }
            match result {
                Ok(found) => {
                    error.set(None);
                    debate.set(Some(found));
                }
                Err(err) => {
                    debate.set(None);
                    error.set(Some(err));
                }
            }
            loading.set(false);
        });
    });
    Effect::new(move |_| {
        if let Some(id) = debate_id.get()
            && debate.get_untracked().as_ref().map(|item| item.id.as_str()) != Some(id.as_str())
        {
            debate.set(None);
            error.set(None);
            load.run(id);
        }
    });

    view! {
        <section class="social-detail-page" data-testid="debate-detail-page">
            <p>
                <a class="btn btn-small" href="/debates">{move || tr("common.back")}</a>
            </p>
            <DetailStates
                loading=loading
                error=error
                has_record=Signal::derive(move || debate.get().is_some())
                error_test_id="debate-detail-error"
                on_retry=Callback::new(move |()| {
                    if let Some(id) = debate_id.get() {
                        load.run(id);
                    }
                })
            />
            {move || {
                debate.get().map(|item| view! {
                    <DebateDetailBody item=item debate=debate />
                })
            }}
        </section>
    }
}

#[component]
fn DebateDetailBody(item: DebateItem, debate: RwSignal<Option<DebateItem>>) -> impl IntoView {
    let status_key = debate_status_key(&item.status);
    let participants = item.participant_count.to_string();
    let arguments = item.argument_count.to_string();
    let reaction_count = ReactionCountItem::total(&item.reactions);
    let sides = StoredValue::new(item.sides.clone());
    let my_side_id = StoredValue::new(item.my_side_id.clone());
    view! {
        <article class="feed-card" data-testid="debate-detail">
            <h1 class="feed-card-title">
                <span class="debate-chip" data-testid="debate-status">
                    {move || tr(status_key)}
                </span>
                <strong dir="auto">{item.title.clone()}</strong>
            </h1>
            {(!item.description.is_empty()).then(|| view! {
                <p class="feed-post-body" dir="auto">{item.description.clone()}</p>
            })}
            <p class="feed-meta">
                <PersonIdentity
                    user_id=item.creator_id.clone()
                    name=item.creator_name.clone()
                />
                {" · "}
                <time title=format_datetime_ms(item.created_at)>
                    {format_relative_now_ms(item.created_at)}
                </time>
                {" · "}
                {move || {
                    tr_params(
                        "debates.meta",
                        &[
                            ("participants", participants.as_str()),
                            ("arguments", arguments.as_str()),
                        ],
                    )
                }}
            </p>
            <Show
                when=move || !sides.get_value().is_empty()
                fallback=|| view! { <></> }
            >
                <ul class="debate-sides" data-testid="debate-sides">
                    <For
                        each=move || sides.get_value()
                        key=|side| side.id.clone()
                        let:side
                    >
                        <DebateSideRow side=side my_side_id=my_side_id.get_value() />
                    </For>
                </ul>
            </Show>
            <div class="feed-card-actions">
                <AssociatedLink node_kind=item.node_kind.clone() node_id=item.node_id.clone() />
                <ReactionControl
                    target_kind="debate"
                    target_id=item.id.clone()
                    initial_count=reaction_count
                    initial_my_reaction=item.my_reaction.clone()
                />
                <ReportButton target_kind="debate".to_string() target_id=item.id.clone() />
            </div>
            <DebateActions item=item.clone() debate=debate />
        </article>
        <DebateArguments item=item on_changed=Callback::new(move |()| {
            // Refresh counts/participation from the server after
            // argument changes (posting joins implicitly).
            if let Some(current) = debate.get() {
                let id = current.id.clone();
                spawn_local(async move {
                    if let Ok(found) = get_debate(&id).await {
                        debate.set(Some(found));
                    }
                });
            }
        }) />
    }
}

#[component]
fn DebateSideRow(side: DebateSideItem, my_side_id: Option<String>) -> impl IntoView {
    let count = side.participant_count.to_string();
    let is_mine = my_side_id.as_deref() == Some(side.id.as_str());
    view! {
        <li class="debate-side" data-testid="debate-side">
            <span dir="auto">{side.label.clone()}</span>
            <span class="feed-meta">
                {move || {
                    tr_params(
                        "debates.side_participants",
                        &[("count", count.as_str())],
                    )
                }}
            </span>
            {is_mine.then(|| view! {
                <span class="feed-kind-chip" data-testid="debate-my-side">
                    {move || tr("debates.my_side")}
                </span>
            })}
        </li>
    }
}

/// Join/leave (with side choice) plus creator/admin controls.
#[component]
fn DebateActions(item: DebateItem, debate: RwSignal<Option<DebateItem>>) -> impl IntoView {
    let is_admin = admin_signal();
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let editing: RwSignal<bool> = RwSignal::new(false);
    let chosen_side: RwSignal<String> = RwSignal::new(item.my_side_id.clone().unwrap_or_default());
    let navigate = use_navigate();
    let item_id = item.id.clone();
    let status = item.status.clone();
    let is_creator = item.is_creator;
    let is_participant = item.is_participant;
    let session = use_session();
    let resolved = crate::api::use_session_resolved();
    let signed_in = Signal::derive(move || session.get().is_some());
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let sides = StoredValue::new(item.sides.clone());
    let can_manage = Signal::derive(move || is_creator || is_admin.get());
    let is_open = status == "open";

    let join = Callback::new(move |()| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = item_id.clone();
        spawn_local(async move {
            let side = chosen_side.get();
            let result = join_debate(&id, (!side.is_empty()).then_some(side.as_str())).await;
            match result {
                Ok(updated) => debate.set(Some(updated)),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });
    let leave_id = item.id.clone();
    let leave = Callback::new(move |()| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = leave_id.clone();
        spawn_local(async move {
            match leave_debate(&id).await {
                Ok(updated) => debate.set(Some(updated)),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });
    let status_id = item.id.clone();
    let set_status: Callback<&'static str> = Callback::new(move |action: &'static str| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = status_id.clone();
        spawn_local(async move {
            match set_debate_status(&id, action).await {
                Ok(updated) => debate.set(Some(updated)),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });
    let delete_id = item.id.clone();
    let delete = Callback::new(move |()| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = delete_id.clone();
        let navigate = navigate.clone();
        spawn_local(async move {
            match delete_debate(&id).await {
                Ok(()) => navigate("/debates", Default::default()),
                Err(err) => {
                    error.set(Some(err));
                    pending.set(false);
                }
            }
        });
    });

    view! {
        <div class="social-actions" data-testid="debate-actions">
            <Show when=move || anonymous.get() && is_open fallback=|| view! { <></> }>
                <crate::components::states::SignInPrompt message_key="auth.sign_in_to_join_debate" />
            </Show>
            <Show when=move || is_open && signed_in.get() && !is_creator fallback=|| view! { <></> }>
                <Show
                    when=move || !sides.get_value().is_empty()
                    fallback=|| view! { <></> }
                >
                    <label class="form-field debate-side-picker">
                        <span>{move || tr("debates.choose_side")}</span>
                        <select
                            data-testid="debate-join-side"
                            prop:value=move || chosen_side.get()
                            on:change=move |ev| {
                                chosen_side.set(event_target_value(&ev))
                            }
                        >
                            <option value="">{move || tr("debates.no_side")}</option>
                            <For
                                each=move || sides.get_value()
                                key=|side| side.id.clone()
                                let:side
                            >
                                <option value=side.id.clone()>{side.label.clone()}</option>
                            </For>
                        </select>
                    </label>
                </Show>
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="debate-join"
                    disabled=move || pending.get()
                    on:click=move |_| join.run(())
                >
                    {move || {
                        tr(if is_participant {
                            "debates.update_side"
                        } else {
                            "debates.join"
                        })
                    }}
                </button>
            </Show>
            <Show
                when=move || is_participant && !is_creator
                fallback=|| view! { <></> }
            >
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="debate-leave"
                    disabled=move || pending.get()
                    on:click=move |_| leave.run(())
                >
                    {move || tr("debates.leave")}
                </button>
            </Show>
            <Show when=move || !is_open fallback=|| view! { <></> }>
                <span class="feed-meta" data-testid="debate-closed-note">
                    {move || tr("debates.closed_note")}
                </span>
            </Show>
            <Show when=move || can_manage.get() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="debate-edit-open"
                    aria-expanded=move || editing.get().to_string()
                    disabled=move || pending.get()
                    on:click=move |_| editing.update(|open| *open = !*open)
                >
                    {move || tr("common.edit")}
                </button>
                {if is_open {
                    view! {
                        <button
                            type="button"
                            class="btn btn-small"
                            data-testid="debate-close"
                            disabled=move || pending.get()
                            on:click=move |_| set_status.run("close")
                        >
                            {move || tr("debates.close")}
                        </button>
                    }
                    .into_any()
                } else {
                    view! {
                        <button
                            type="button"
                            class="btn btn-small"
                            data-testid="debate-reopen"
                            disabled=move || pending.get()
                            on:click=move |_| set_status.run("reopen")
                        >
                            {move || tr("debates.reopen")}
                        </button>
                    }
                    .into_any()
                }}
                <ConfirmButton
                    label_key="debates.delete"
                    test_id="debate-delete"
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
                <DebateEditForm
                    item=item.clone()
                    on_saved=Callback::new(move |updated: DebateItem| {
                        editing.set(false);
                        debate.set(Some(updated));
                    })
                    on_cancel=Callback::new(move |()| editing.set(false))
                />
            </Show>
        </div>
    }
}

#[component]
fn DebateEditForm(
    item: DebateItem,
    #[prop(into)] on_saved: Callback<DebateItem>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let title: RwSignal<String> = RwSignal::new(item.title.clone());
    let description: RwSignal<String> = RwSignal::new(item.description.clone());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let item_id = item.id.clone();
    let submit = Callback::new(move |()| {
        if pending.get() || title.get().trim().is_empty() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = item_id.clone();
        spawn_local(async move {
            match update_debate(&id, title.get().trim(), description.get().trim()).await {
                Ok(updated) => on_saved.run(updated),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });
    view! {
        <div class="social-form" data-testid="debate-edit-form">
            <label class="form-field">
                <span>{move || tr("content.entry_title")}</span>
                <input
                    type="text"
                    dir="auto"
                    data-testid="debate-edit-title"
                    prop:value=move || title.get()
                    on:input=move |ev| title.set(event_target_value(&ev))
                />
            </label>
            <label class="form-field">
                <span>{move || tr("content.entry_description")}</span>
                <textarea
                    rows="2"
                    dir="auto"
                    data-testid="debate-edit-description"
                    prop:value=move || description.get()
                    on:input=move |ev| description.set(event_target_value(&ev))
                ></textarea>
            </label>
            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="debate-edit-submit"
                    disabled=move || pending.get() || title.get().trim().is_empty()
                    on:click=move |_| submit.run(())
                >
                    {move || tr("common.save")}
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

/// Arguments list + composer. Top-level arguments render with
/// their one level of replies grouped beneath them.
#[component]
fn DebateArguments(item: DebateItem, #[prop(into)] on_changed: Callback<()>) -> impl IntoView {
    let arguments: RwSignal<Vec<DebateArgumentItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let debate_id = item.id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        let id = debate_id.clone();
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_debate_arguments_page(&id, token.as_deref()).await {
                Ok(page) => {
                    error.set(None);
                    has_more.set(page.next_page_token.is_some());
                    next_token.set(page.next_page_token);
                    if append {
                        arguments.update(|current| {
                            for item in page.items {
                                if !current.iter().any(|seen| seen.id == item.id) {
                                    current.push(item);
                                }
                            }
                        });
                    } else {
                        arguments.set(page.items);
                    }
                    has_items.set(!arguments.get().is_empty());
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(false);
    let reload = Callback::new(move |()| {
        load.run(false);
        on_changed.run(());
    });
    let is_open = item.status == "open";
    let session = use_session();
    let resolved = crate::api::use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let thread_debate = item.clone();
    let composer_debate = item;
    view! {
        <section class="content-section" data-testid="debate-arguments">
            <div class="content-section-header">
                <h2>{move || tr("debates.arguments_title")}</h2>
            </div>
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || arguments.get().is_empty())
                empty_key="debates.arguments_empty"
                on_retry=Callback::new(move |()| load.run(false))
            />
            <div class="feed-list">
                <For
                    each=move || {
                        arguments
                            .get()
                            .into_iter()
                            .filter(|argument| argument.parent_argument_id.is_none())
                            .collect::<Vec<_>>()
                    }
                    key=|argument| argument.id.clone()
                    let:argument
                >
                    <ArgumentThread
                        argument=argument
                        all=arguments
                        debate=thread_debate.clone()
                        on_changed=reload
                    />
                </For>
            </div>
            <crate::components::states::LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="debate-arguments-load-more"
            />
            {if is_open {
                view! {
                    <Show when=move || anonymous.get() fallback=move || view! {
                        <ArgumentComposer
                            debate=composer_debate.clone()
                            parent_id=None
                            on_posted=reload
                        />
                    }>
                        <crate::components::states::SignInPrompt message_key="auth.sign_in_to_debate" />
                    </Show>
                }
                .into_any()
            } else {
                view! {
                    <p class="hint" data-testid="debate-arguments-closed">
                        {move || tr("debates.closed_note")}
                    </p>
                }
                .into_any()
            }}
        </section>
    }
}

/// One top-level argument plus its replies.
#[component]
fn ArgumentThread(
    argument: DebateArgumentItem,
    all: RwSignal<Vec<DebateArgumentItem>>,
    debate: DebateItem,
    #[prop(into)] on_changed: Callback<()>,
) -> impl IntoView {
    let parent_id = argument.id.clone();
    let reply_parent_id = parent_id.clone();
    let replying: RwSignal<bool> = RwSignal::new(false);
    let is_open = debate.status == "open";
    let row_debate = debate.clone();
    let replies_debate = debate.clone();
    let composer_debate = StoredValue::new(debate);
    let reply_parent = StoredValue::new(reply_parent_id);
    view! {
        <div class="debate-thread">
            <ArgumentRow
                argument=argument
                debate=row_debate
                on_changed=on_changed
            />
            <div class="debate-replies">
                <For
                    each=move || {
                        all.get()
                            .into_iter()
                            .filter(|reply| {
                                reply.parent_argument_id.as_deref()
                                    == Some(parent_id.as_str())
                            })
                            .collect::<Vec<_>>()
                    }
                    key=|reply| reply.id.clone()
                    let:reply
                >
                    <ArgumentRow
                        argument=reply
                        debate=replies_debate.clone()
                        on_changed=on_changed
                    />
                </For>
            </div>
            <Show when=move || is_open fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="debate-reply-open"
                    aria-expanded=move || replying.get().to_string()
                    on:click=move |_| replying.update(|open| *open = !*open)
                >
                    {move || tr("debates.reply")}
                </button>
                <Show when=move || replying.get() fallback=|| view! { <></> }>
                    <ArgumentComposer
                        debate=composer_debate.get_value()
                        parent_id=Some(reply_parent.get_value())
                        on_posted=Callback::new(move |()| {
                            replying.set(false);
                            on_changed.run(());
                        })
                    />
                </Show>
            </Show>
        </div>
    }
}

/// One argument: author, side label, body, reactions, delete
/// (author/admin).
#[component]
fn ArgumentRow(
    argument: DebateArgumentItem,
    debate: DebateItem,
    #[prop(into)] on_changed: Callback<()>,
) -> impl IntoView {
    let session = use_session();
    let is_admin = admin_signal();
    let author_id = argument.author_id.clone();
    let can_delete = Signal::derive(move || {
        is_admin.get() || session.get().is_some_and(|user| user.id == author_id)
    });
    let side_label = argument.side_id.as_ref().and_then(|side_id| {
        debate
            .sides
            .iter()
            .find(|side| &side.id == side_id)
            .map(|side| side.label.clone())
    });
    let reaction_count = ReactionCountItem::total(&argument.reactions);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let debate_id = debate.id.clone();
    let argument_id = argument.id.clone();
    let delete = Callback::new(move |()| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let debate_id = debate_id.clone();
        let argument_id = argument_id.clone();
        spawn_local(async move {
            match delete_debate_argument(&debate_id, &argument_id).await {
                Ok(()) => on_changed.run(()),
                Err(err) => {
                    error.set(Some(err));
                    pending.set(false);
                }
            }
        });
    });
    view! {
        <article class="feed-card" data-testid="debate-argument">
            <p class="feed-meta">
                {match argument.author_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=argument.author_id.clone()
                            name=argument.author_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=argument.author_id.clone()
                            name=argument.author_name.clone()
                        />
                    }
                    .into_any(),
                }}
                {" · "}
                <time title=format_datetime_ms(argument.created_at)>
                    {format_relative_now_ms(argument.created_at)}
                </time>
                {side_label.map(|label| view! {
                    {" · "}
                    <span class="debate-chip" dir="auto">{label}</span>
                })}
            </p>
            <p class="feed-post-body" dir="auto">{argument.body.clone()}</p>
            <div class="feed-card-actions">
                <ReactionControl
                    target_kind="debate_argument"
                    target_id=argument.id.clone()
                    initial_count=reaction_count
                    initial_my_reaction=argument.my_reaction.clone()
                />
                <Show when=move || !can_delete.get() fallback=|| view! { <></> }>
                    <ReportButton
                        target_kind="debate_argument".to_string()
                        target_id=argument.id.clone()
                    />
                </Show>
                <Show when=move || can_delete.get() fallback=|| view! { <></> }>
                    <ConfirmButton
                        label_key="common.delete"
                        test_id="debate-argument-delete"
                        disabled=Signal::derive(move || pending.get())
                        on_confirm=delete
                    />
                </Show>
            </div>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </article>
    }
}

/// Argument composer (top-level or reply), with side choice
/// when the debate defines sides. Posting joins the debate
/// implicitly server-side.
#[component]
fn ArgumentComposer(
    debate: DebateItem,
    parent_id: Option<String>,
    #[prop(into)] on_posted: Callback<()>,
) -> impl IntoView {
    let body: RwSignal<String> = RwSignal::new(String::new());
    let chosen_side: RwSignal<String> =
        RwSignal::new(debate.my_side_id.clone().unwrap_or_default());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let sides = StoredValue::new(debate.sides.clone());
    let debate_id = debate.id.clone();
    let submit = Callback::new(move |()| {
        if pending.get() || body.get().trim().is_empty() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = debate_id.clone();
        let parent = parent_id.clone();
        spawn_local(async move {
            let side = chosen_side.get();
            let result = create_debate_argument(
                &id,
                body.get().trim(),
                (!side.is_empty()).then_some(side.as_str()),
                parent.as_deref(),
            )
            .await;
            match result {
                Ok(_) => {
                    body.set(String::new());
                    on_posted.run(());
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });
    view! {
        <div class="comment-composer" data-testid="debate-argument-composer">
            <Show
                when=move || !sides.get_value().is_empty()
                fallback=|| view! { <></> }
            >
                <label class="form-field debate-side-picker">
                    <span>{move || tr("debates.choose_side")}</span>
                    <select
                        data-testid="debate-argument-side"
                        prop:value=move || chosen_side.get()
                        on:change=move |ev| chosen_side.set(event_target_value(&ev))
                    >
                        <option value="">{move || tr("debates.no_side")}</option>
                        <For
                            each=move || sides.get_value()
                            key=|side| side.id.clone()
                            let:side
                        >
                            <option value=side.id.clone()>{side.label.clone()}</option>
                        </For>
                    </select>
                </label>
            </Show>
            <textarea
                rows="3"
                dir="auto"
                data-testid="debate-argument-input"
                aria-label=move || tr("debates.argument_placeholder")
                placeholder=move || tr("debates.argument_placeholder")
                prop:value=move || body.get()
                on:input=move |ev| body.set(event_target_value(&ev))
            ></textarea>
            <button
                type="button"
                class="btn btn-primary btn-small"
                data-testid="debate-argument-submit"
                disabled=move || pending.get() || body.get().trim().is_empty()
                on:click=move |_| submit.run(())
            >
                {move || tr("debates.argument_post")}
            </button>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </div>
    }
}
