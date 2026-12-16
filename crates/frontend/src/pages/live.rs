//! Live sessions (`/live`, `/live/:id`) — Phase UI-5.
//!
//! Listing with backend status filters and a create form;
//! detail with host identity, lifecycle status, viewer count,
//! associated content, join/leave, session messages, and
//! host/admin create-edit-start-end-cancel-delete controls.
//!
//! Transport honesty (plan §3.6/§5.7): there is no in-platform
//! streaming. The only transport is the backend's external join
//! URL seam, always labelled external; a session without one
//! says so instead of implying video. Joining grants no content
//! access — visibility follows the associated content and the
//! server answers `not_found` for invisible sessions.

use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, LiveMessageItem, LiveSessionItem, create_live_message, create_live_session_full,
    delete_live_message, delete_live_session, get_live_session, join_live_session,
    leave_live_session, list_live_messages_page, list_live_sessions_page, transition_live_session,
    update_live_session, url_encode, use_session,
};
use crate::components::content_social::live_status_key;
use crate::components::icons::Icon;
use crate::components::social::{PersonIdentity, ReportButton};
use crate::components::social_detail::{
    AssociatedLink, ConfirmButton, DetailStates, FilterTabs, ListStates, NodePicker, PickedNode,
    admin_signal,
};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_params};

const STATUS_FILTERS: [(&str, &str); 5] = [
    ("all", "feed.category.all"),
    ("live", "live.status.live"),
    ("scheduled", "live.status.scheduled"),
    ("ended", "live.status.ended"),
    ("cancelled", "live.status.cancelled"),
];

/// Parse a `datetime-local` value to epoch milliseconds in the
/// browser's timezone. Host builds (unit tests) have no browser
/// clock and return `None`.
pub fn parse_datetime_local(value: &str) -> Option<i64> {
    if value.trim().is_empty() {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let parsed = js_sys::Date::parse(value);
        if parsed.is_nan() {
            None
        } else {
            Some(parsed as i64)
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

fn parse_range(value: &str) -> Option<i64> {
    value.trim().parse::<i64>().ok().filter(|value| *value >= 0)
}

/// Live sessions listing (`/live`).
#[component]
pub fn LivePage() -> impl IntoView {
    let items: RwSignal<Vec<LiveSessionItem>> = RwSignal::new(Vec::new());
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
            let result = list_live_sessions_page(filter, token.as_deref()).await;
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
        <section class="social-list-page" data-testid="live-page">
            <div class="page-header-row">
                <div class="page-header-title">
                    <span class="page-title-icon" aria-hidden="true">
                        <Icon kind="live" />
                    </span>
                    <div>
                        <h1>{move || tr("live.title")}</h1>
                        <p class="page-subtitle">{move || tr("live.subtitle")}</p>
                    </div>
                </div>
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="live-create-open"
                    disabled=move || anonymous.get()
                    title=move || if anonymous.get() { tr("auth.sign_in_to_broadcast") } else { String::new() }
                    aria-expanded=move || creating.get().to_string()
                    on:click=move |_| creating.update(|open| *open = !*open)
                >
                    {move || tr("content.live_create")}
                </button>
            </div>
            <Show when=move || creating.get() fallback=|| view! { <></> }>
                <LiveCreateForm
                    on_created=Callback::new(move |_: LiveSessionItem| {
                        creating.set(false);
                        load.run(false);
                    })
                    on_cancel=Callback::new(move |()| creating.set(false))
                />
            </Show>
            <FilterTabs
                options=STATUS_FILTERS.to_vec()
                value=status
                test_prefix="live-filter"
                on_change=Callback::new(move |_| load.run(false))
            />
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="live.empty"
                on_retry=reload
            />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <crate::components::states::SignInPrompt message_key="auth.sign_in_to_broadcast" />
            </Show>
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <LiveCard item=item />
                </For>
            </div>
            <crate::components::states::LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="live-load-more"
            />
        </section>
    }
}

/// One session in the listing: status, title (detail link),
/// host, viewers, schedule, external join and associated
/// content.
#[component]
fn LiveCard(item: LiveSessionItem) -> impl IntoView {
    let detail_href = format!("/live/{}", url_encode(&item.id));
    let status_key = live_status_key(&item.status);
    let is_live = item.status == "live";
    let viewers = item.viewer_count.to_string();
    let scheduled = item
        .scheduled_at
        .filter(|_| item.status == "scheduled")
        .map(format_datetime_ms);
    let join_url = item.join_url.clone();
    view! {
        <article class="feed-card" data-testid="live-card">
            <p class="feed-card-title">
                {if is_live {
                    view! { <span class="live-badge">{move || tr("feed.live_badge")}</span> }
                        .into_any()
                } else {
                    view! {
                        <span class="feed-kind-chip">{move || tr(status_key)}</span>
                    }
                        .into_any()
                }}
                <a href=detail_href dir="auto" data-testid="live-open">
                    {item.title.clone()}
                </a>
            </p>
            {(!item.description.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.description.clone()}</p>
            })}
            <p class="feed-meta">
                {match item.host_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=item.host_id.clone()
                            name=item.host_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=item.host_id.clone()
                            name=item.host_name.clone()
                        />
                    }
                    .into_any(),
                }}
                {" · "}
                {move || tr_params("live.viewers_count", &[("count", viewers.as_str())])}
                {scheduled.map(|when| view! {
                    {" · "}
                    {move || tr_params("live.scheduled_for", &[("date", when.as_str())])}
                })}
            </p>
            <div class="feed-card-actions">
                <AssociatedLink node_kind=item.node_kind.clone() node_id=item.node_id.clone() />
                {join_url.map(|url| view! {
                    <a
                        class="btn btn-small"
                        href=url
                        target="_blank"
                        rel="noopener noreferrer"
                    >
                        {move || tr("live.external_join")}
                        {" "}
                        <Icon kind="external-link" />
                    </a>
                })}
            </div>
        </article>
    }
}

/// Create-session form: association picker, title, description,
/// optional schedule, optional external join URL and presented
/// range. No transport is invented — an empty URL means the
/// session has no external destination.
#[component]
fn LiveCreateForm(
    #[prop(into)] on_created: Callback<LiveSessionItem>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let association: RwSignal<Option<PickedNode>> = RwSignal::new(None);
    let title: RwSignal<String> = RwSignal::new(String::new());
    let description: RwSignal<String> = RwSignal::new(String::new());
    let scheduled: RwSignal<String> = RwSignal::new(String::new());
    let join_url: RwSignal<String> = RwSignal::new(String::new());
    let presented_from: RwSignal<String> = RwSignal::new(String::new());
    let presented_to: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let submit = Callback::new(move |()| {
        if pending.get() || title.get().trim().is_empty() || association.get().is_none() {
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            let (node_kind, node_id, _) = association.get().unwrap_or_default();
            let url = join_url.get();
            let url = url.trim();
            let result = create_live_session_full(
                &node_kind,
                &node_id,
                title.get().trim(),
                description.get().trim(),
                parse_datetime_local(&scheduled.get()),
                (!url.is_empty()).then_some(url),
                parse_range(&presented_from.get()),
                parse_range(&presented_to.get()),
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
        <div class="social-form feed-card" data-testid="live-create-form">
            <NodePicker selected=association test_prefix="live-create" />
            <LiveFields
                title=title
                description=description
                scheduled=scheduled
                join_url=join_url
                presented_from=presented_from
                presented_to=presented_to
                test_prefix="live-create"
            />
            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="live-create-submit"
                    disabled=move || {
                        pending.get()
                            || title.get().trim().is_empty()
                            || association.get().is_none()
                    }
                    on:click=move |_| submit.run(())
                >
                    {move || tr("content.live_create_submit")}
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

/// Title/description/schedule/transport/range fields shared by
/// the create and edit forms.
#[component]
fn LiveFields(
    title: RwSignal<String>,
    description: RwSignal<String>,
    scheduled: RwSignal<String>,
    join_url: RwSignal<String>,
    presented_from: RwSignal<String>,
    presented_to: RwSignal<String>,
    test_prefix: &'static str,
) -> impl IntoView {
    view! {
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
            <span>{move || tr("content.entry_description")}</span>
            <textarea
                rows="2"
                dir="auto"
                data-testid=format!("{test_prefix}-description")
                prop:value=move || description.get()
                on:input=move |ev| description.set(event_target_value(&ev))
            ></textarea>
        </label>
        <label class="form-field">
            <span>{move || tr("live.scheduled_at_label")}</span>
            <input
                type="datetime-local"
                data-testid=format!("{test_prefix}-scheduled-at")
                prop:value=move || scheduled.get()
                on:input=move |ev| scheduled.set(event_target_value(&ev))
            />
        </label>
        <label class="form-field">
            <span>{move || tr("live.join_url_label")}</span>
            <input
                type="url"
                dir="ltr"
                data-testid=format!("{test_prefix}-join-url")
                placeholder="https://"
                prop:value=move || join_url.get()
                on:input=move |ev| join_url.set(event_target_value(&ev))
            />
        </label>
        <p class="feed-meta">{move || tr("live.transport_note")}</p>
        <div class="social-form-row">
            <label class="form-field">
                <span>{move || tr("live.presented_from_label")}</span>
                <input
                    type="number"
                    min="0"
                    data-testid=format!("{test_prefix}-presented-from")
                    prop:value=move || presented_from.get()
                    on:input=move |ev| presented_from.set(event_target_value(&ev))
                />
            </label>
            <label class="form-field">
                <span>{move || tr("live.presented_to_label")}</span>
                <input
                    type="number"
                    min="0"
                    data-testid=format!("{test_prefix}-presented-to")
                    prop:value=move || presented_to.get()
                    on:input=move |ev| presented_to.set(event_target_value(&ev))
                />
            </label>
        </div>
    }
}

/// Session detail (`/live/:id`). The body mounts once per id;
/// mutations adopt the server-returned session.
#[component]
pub fn LiveDetailPage() -> impl IntoView {
    let params = use_params_map();
    let session_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let session: RwSignal<Option<LiveSessionItem>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);

    let load: Callback<String> = Callback::new(move |id: String| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        loading.set(true);
        spawn_local(async move {
            let result = get_live_session(&id).await;
            if generation.get() != mine {
                return;
            }
            match result {
                Ok(found) => {
                    error.set(None);
                    session.set(Some(found));
                }
                Err(err) => {
                    session.set(None);
                    error.set(Some(err));
                }
            }
            loading.set(false);
        });
    });
    Effect::new(move |_| {
        if let Some(id) = session_id.get()
            && session
                .get_untracked()
                .as_ref()
                .map(|item| item.id.as_str())
                != Some(id.as_str())
        {
            session.set(None);
            error.set(None);
            load.run(id);
        }
    });

    view! {
        <section class="social-detail-page" data-testid="live-detail-page">
            <p>
                <a class="btn btn-small" href="/live">{move || tr("common.back")}</a>
            </p>
            <DetailStates
                loading=loading
                error=error
                has_record=Signal::derive(move || session.get().is_some())
                error_test_id="live-detail-error"
                on_retry=Callback::new(move |()| {
                    if let Some(id) = session_id.get() {
                        load.run(id);
                    }
                })
            />
            {move || {
                session.get().map(|item| view! {
                    <LiveDetailBody item=item session=session />
                })
            }}
        </section>
    }
}

/// Detail body: identity/status/meta, actions, messages.
#[component]
fn LiveDetailBody(
    item: LiveSessionItem,
    session: RwSignal<Option<LiveSessionItem>>,
) -> impl IntoView {
    let status_key = live_status_key(&item.status);
    let is_live = item.status == "live";
    let viewers = item.viewer_count.to_string();
    let scheduled = item.scheduled_at.map(format_datetime_ms);
    let started = item.started_at.map(format_datetime_ms);
    let ended = item.ended_at.map(format_datetime_ms);
    let join_url = item.join_url.clone();
    let presented = match (item.presented_from, item.presented_to) {
        (Some(from), Some(to)) => Some((from.to_string(), to.to_string())),
        _ => None,
    };
    view! {
        <article class="feed-card" data-testid="live-detail">
            <h1 class="feed-card-title">
                {if is_live {
                    view! { <span class="live-badge">{move || tr("feed.live_badge")}</span> }
                        .into_any()
                } else {
                    view! {
                        <span class="feed-kind-chip" data-testid="live-status">
                            {move || tr(status_key)}
                        </span>
                    }
                        .into_any()
                }}
                <strong dir="auto">{item.title.clone()}</strong>
            </h1>
            {(!item.description.is_empty()).then(|| view! {
                <p class="feed-post-body" dir="auto">{item.description.clone()}</p>
            })}
            <p class="feed-meta">
                <PersonIdentity
                    user_id=item.host_id.clone()
                    name=item.host_name.clone()
                />
                {" · "}
                <span data-testid="live-viewers">
                    {move || {
                        tr_params("live.viewers_count", &[("count", viewers.as_str())])
                    }}
                </span>
            </p>
            {scheduled.map(|when| view! {
                <p class="feed-meta">
                    {move || tr_params("live.scheduled_for", &[("date", when.as_str())])}
                </p>
            })}
            {started.map(|when| view! {
                <p class="feed-meta">
                    {move || tr_params("live.started_at", &[("date", when.as_str())])}
                </p>
            })}
            {ended.map(|when| view! {
                <p class="feed-meta">
                    {move || tr_params("live.ended_at", &[("date", when.as_str())])}
                </p>
            })}
            {presented.map(|(from, to)| view! {
                <p class="feed-meta">
                    {move || {
                        tr_params(
                            "live.presented_range",
                            &[("from", from.as_str()), ("to", to.as_str())],
                        )
                    }}
                </p>
            })}
            <div class="feed-card-actions">
                <AssociatedLink node_kind=item.node_kind.clone() node_id=item.node_id.clone() />
                {match join_url {
                    Some(url) => view! {
                        <a
                            class="btn btn-small"
                            data-testid="live-external-join"
                            href=url
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            {move || tr("live.external_join")}
                            {" "}
                            <Icon kind="external-link" />
                        </a>
                    }
                        .into_any(),
                    None => view! {
                        <span class="feed-meta" data-testid="live-no-transport">
                            {move || tr("live.no_external_session")}
                        </span>
                    }
                        .into_any(),
                }}
                <ReportButton target_kind="live_session".to_string() target_id=item.id.clone() />
            </div>
            <LiveActions item=item.clone() live_session=session />
        </article>
        <LiveMessages item=item />
    }
}

/// Join/leave plus host/admin lifecycle controls. Control
/// visibility derives reactively from the returned flags and
/// the session role; the server remains the authority and any
/// refusal renders as a localized error.
#[component]
fn LiveActions(
    item: LiveSessionItem,
    live_session: RwSignal<Option<LiveSessionItem>>,
) -> impl IntoView {
    let is_admin = admin_signal();
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let editing: RwSignal<bool> = RwSignal::new(false);
    let navigate = use_navigate();
    let item_id = item.id.clone();
    let is_scheduled = item.status == "scheduled";
    let is_live_status = item.status == "live";
    let is_host = item.is_host;
    let is_participant = item.is_participant;
    let can_manage = Signal::derive(move || is_host || is_admin.get());
    let session = use_session();
    let resolved = crate::api::use_session_resolved();
    let signed_in = Signal::derive(move || session.get().is_some());
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let joinable = is_scheduled || is_live_status;

    let run: Callback<&'static str> = Callback::new(move |action: &'static str| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = item_id.clone();
        spawn_local(async move {
            let result = match action {
                "join" => join_live_session(&id).await,
                "leave" => leave_live_session(&id).await,
                other => transition_live_session(&id, other).await,
            };
            match result {
                Ok(updated) => live_session.set(Some(updated)),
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
            match delete_live_session(&id).await {
                Ok(()) => navigate("/live", Default::default()),
                Err(err) => {
                    error.set(Some(err));
                    pending.set(false);
                }
            }
        });
    });

    view! {
        <div class="social-actions" data-testid="live-actions">
            <Show when=move || anonymous.get() && joinable fallback=|| view! { <></> }>
                <crate::components::states::SignInPrompt message_key="auth.sign_in_to_join_live" />
            </Show>
            <Show
                when=move || joinable && signed_in.get() && !is_host && !is_participant
                fallback=|| view! { <></> }
            >
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="live-join"
                    disabled=move || pending.get()
                    on:click=move |_| run.run("join")
                >
                    {move || tr("live.join")}
                </button>
            </Show>
            <Show
                when=move || joinable && !is_host && is_participant
                fallback=|| view! { <></> }
            >
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="live-leave"
                    disabled=move || pending.get()
                    on:click=move |_| run.run("leave")
                >
                    {move || tr("live.leave")}
                </button>
            </Show>
            <Show
                when=move || can_manage.get() && is_scheduled
                fallback=|| view! { <></> }
            >
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="live-start"
                    disabled=move || pending.get()
                    on:click=move |_| run.run("start")
                >
                    {move || tr("live.start")}
                </button>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="live-cancel-session"
                    disabled=move || pending.get()
                    on:click=move |_| run.run("cancel")
                >
                    {move || tr("live.cancel_session")}
                </button>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="live-edit-open"
                    aria-expanded=move || editing.get().to_string()
                    disabled=move || pending.get()
                    on:click=move |_| editing.update(|open| *open = !*open)
                >
                    {move || tr("common.edit")}
                </button>
            </Show>
            <Show
                when=move || can_manage.get() && is_live_status
                fallback=|| view! { <></> }
            >
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="live-end"
                    disabled=move || pending.get()
                    on:click=move |_| run.run("end")
                >
                    {move || tr("live.end")}
                </button>
            </Show>
            <Show when=move || can_manage.get() fallback=|| view! { <></> }>
                <ConfirmButton
                    label_key="live.delete"
                    test_id="live-delete"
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
                <LiveEditForm
                    item=item.clone()
                    on_saved=Callback::new(move |updated: LiveSessionItem| {
                        editing.set(false);
                        live_session.set(Some(updated));
                    })
                    on_cancel=Callback::new(move |()| editing.set(false))
                />
            </Show>
        </div>
    }
}

/// Edit form for a scheduled session (host/admin). The PATCH
/// contract cannot clear the schedule or presented range, so
/// empty fields leave them unchanged.
#[component]
fn LiveEditForm(
    item: LiveSessionItem,
    #[prop(into)] on_saved: Callback<LiveSessionItem>,
    #[prop(into)] on_cancel: Callback<()>,
) -> impl IntoView {
    let title: RwSignal<String> = RwSignal::new(item.title.clone());
    let description: RwSignal<String> = RwSignal::new(item.description.clone());
    let scheduled: RwSignal<String> = RwSignal::new(String::new());
    let join_url: RwSignal<String> = RwSignal::new(item.join_url.clone().unwrap_or_default());
    let presented_from: RwSignal<String> = RwSignal::new(
        item.presented_from
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
    let presented_to: RwSignal<String> = RwSignal::new(
        item.presented_to
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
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
            let url = join_url.get();
            let url = url.trim();
            let result = update_live_session(
                &id,
                title.get().trim(),
                description.get().trim(),
                parse_datetime_local(&scheduled.get()),
                (!url.is_empty()).then_some(url),
                parse_range(&presented_from.get()),
                parse_range(&presented_to.get()),
            )
            .await;
            match result {
                Ok(updated) => on_saved.run(updated),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });
    view! {
        <div class="social-form" data-testid="live-edit-form">
            <LiveFields
                title=title
                description=description
                scheduled=scheduled
                join_url=join_url
                presented_from=presented_from
                presented_to=presented_to
                test_prefix="live-edit"
            />
            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="live-edit-submit"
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

/// Session discussion: readable by anyone who may view the
/// session; posting requires a live session and current
/// participation (the composer renders only then, and the
/// server enforces it). Delete is author-or-admin.
#[component]
fn LiveMessages(item: LiveSessionItem) -> impl IntoView {
    let messages: RwSignal<Vec<LiveMessageItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let session_id = item.id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        let id = session_id.clone();
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_live_messages_page(&id, token.as_deref()).await {
                Ok(page) => {
                    error.set(None);
                    has_more.set(page.next_page_token.is_some());
                    next_token.set(page.next_page_token);
                    if append {
                        messages.update(|current| {
                            for item in page.items {
                                if !current.iter().any(|seen| seen.id == item.id) {
                                    current.push(item);
                                }
                            }
                        });
                    } else {
                        messages.set(page.items);
                    }
                    has_items.set(!messages.get().is_empty());
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(false);
    let reload: Callback<()> = Callback::new(move |()| load.run(false));
    let can_post = item.status == "live" && item.is_participant;
    let row_session_id = item.id.clone();
    let composer_session_id = item.id.clone();
    let status_for_note = item.status.clone();
    view! {
        <section class="content-section" data-testid="live-messages">
            <div class="content-section-header">
                <h2>{move || tr("live.messages_title")}</h2>
            </div>
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || messages.get().is_empty())
                empty_key="live.messages_empty"
                on_retry=reload
            />
            <div class="feed-list">
                <For
                    each=move || messages.get()
                    key=|message| message.id.clone()
                    let:message
                >
                    <LiveMessageRow
                        message=message
                        session_id=row_session_id.clone()
                        on_deleted=reload
                    />
                </For>
            </div>
            <crate::components::states::LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="live-messages-load-more"
            />
            {if can_post {
                view! {
                    <LiveMessageComposer session_id=composer_session_id on_posted=reload />
                }
                .into_any()
            } else {
                view! {
                    <p class="hint" data-testid="live-messages-readonly">
                        {move || {
                            tr(if status_for_note == "live" {
                                "live.messages_join_to_post"
                            } else {
                                "live.messages_not_live"
                            })
                        }}
                    </p>
                }
                .into_any()
            }}
        </section>
    }
}

#[component]
fn LiveMessageRow(
    message: LiveMessageItem,
    session_id: String,
    #[prop(into)] on_deleted: Callback<()>,
) -> impl IntoView {
    let session = use_session();
    let is_admin = admin_signal();
    let author_id = message.author_id.clone();
    let can_delete = Signal::derive(move || {
        is_admin.get() || session.get().is_some_and(|user| user.id == author_id)
    });
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let message_id = message.id.clone();
    let delete = Callback::new(move |()| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let session_id = session_id.clone();
        let message_id = message_id.clone();
        spawn_local(async move {
            match delete_live_message(&session_id, &message_id).await {
                Ok(()) => on_deleted.run(()),
                Err(err) => {
                    error.set(Some(err));
                    pending.set(false);
                }
            }
        });
    });
    view! {
        <article class="feed-card" data-testid="live-message">
            <p class="feed-meta">
                {match message.author_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=message.author_id.clone()
                            name=message.author_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=message.author_id.clone()
                            name=message.author_name.clone()
                        />
                    }
                    .into_any(),
                }}
                {" · "}
                <time title=format_datetime_ms(message.created_at)>
                    {format_relative_now_ms(message.created_at)}
                </time>
            </p>
            <p class="feed-post-body" dir="auto">{message.body.clone()}</p>
            <div class="feed-card-actions">
                <Show when=move || !can_delete.get() fallback=|| view! { <></> }>
                    <ReportButton
                        target_kind="live_message".to_string()
                        target_id=message.id.clone()
                    />
                </Show>
            <Show when=move || can_delete.get() fallback=|| view! { <></> }>
                    <ConfirmButton
                        label_key="common.delete"
                        test_id="live-message-delete"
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

#[component]
fn LiveMessageComposer(session_id: String, #[prop(into)] on_posted: Callback<()>) -> impl IntoView {
    let body: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let submit = Callback::new(move |()| {
        if pending.get() || body.get().trim().is_empty() {
            return;
        }
        pending.set(true);
        error.set(None);
        let id = session_id.clone();
        spawn_local(async move {
            match create_live_message(&id, body.get().trim()).await {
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
        <div class="comment-composer" data-testid="live-message-composer">
            <textarea
                rows="2"
                dir="auto"
                data-testid="live-message-input"
                aria-label=move || tr("live.message_placeholder")
                placeholder=move || tr("live.message_placeholder")
                prop:value=move || body.get()
                on:input=move |ev| body.set(event_target_value(&ev))
            ></textarea>
            <button
                type="button"
                class="btn btn-primary btn-small"
                data-testid="live-message-submit"
                disabled=move || pending.get() || body.get().trim().is_empty()
                on:click=move |_| submit.run(())
            >
                {move || tr("live.message_post")}
            </button>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_parsing_rejects_negatives_and_garbage() {
        assert_eq!(parse_range("3"), Some(3));
        assert_eq!(parse_range(" 0 "), Some(0));
        assert_eq!(parse_range("-1"), None);
        assert_eq!(parse_range(""), None);
        assert_eq!(parse_range("abc"), None);
    }

    #[test]
    fn empty_schedule_is_none() {
        assert_eq!(parse_datetime_local(""), None);
        assert_eq!(parse_datetime_local("   "), None);
    }
}
