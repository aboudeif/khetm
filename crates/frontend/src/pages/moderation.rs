//! Moderation UI (§2.19): the admin queue (reports, appeals,
//! audit trail), account suspension, the reporter's own
//! reports, and appeals for affected owners. The backend is
//! the authority — non-admins see an explanation, and every
//! admin endpoint re-checks the role server-side. Copyright
//! claimant contact renders only in the admin queue (the API
//! withholds it from everyone else). A claim is never shown as
//! proof of legal ownership.

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, AppealItem, ModerationActionItem, ReportItem, act_on_report, create_appeal,
    decide_appeal, list_moderation_actions_page, list_moderation_appeals_page,
    list_moderation_reports_page, list_my_appeals_page, list_my_reports_page, suspend_user,
    unsuspend_user, use_session,
};
use crate::components::social::PersonIdentity;
use crate::components::states::{EmptyState, ErrorState, LoadMore, LoadingState};
use crate::constants::REPORT_DETAILS_MAX_CHARS;
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_params};

/// Moderation actions the backend supports for a report target
/// kind (mirrors `apply_moderation_action` in core trust service).
/// Offering every action for every target presented controls that
/// always failed with `moderation.unsupported_action` (e.g.
/// restrict/suspend on a post) — found in final rendered journeys.
fn report_actions_for(target_kind: &str) -> &'static [&'static str] {
    match target_kind {
        "user" => &["dismiss", "suspend", "unsuspend"],
        "file" | "folder" | "library" | "post_comment" | "comment" | "live_message"
        | "debate_argument" => &["dismiss", "restrict", "unrestrict", "remove", "restore"],
        // post, live_session, debate, contribution (and any future
        // kind until the backend grows restrict support for it)
        _ => &["dismiss", "remove", "restore"],
    }
}

const APPEAL_TARGET_KINDS: [&str; 12] = [
    "file",
    "folder",
    "library",
    "user",
    "post",
    "post_comment",
    "comment",
    "live_session",
    "live_message",
    "debate",
    "debate_argument",
    "contribution",
];

fn target_label(kind: &str, id: &str) -> String {
    tr_params(
        "moderation.target",
        &[
            ("kind", &tr(&format!("moderation.target_kind.{kind}"))),
            ("id", id),
        ],
    )
}

fn target_href(kind: &str, id: &str) -> Option<String> {
    match kind {
        "file" | "folder" => Some(format!("/content/{id}")),
        "library" => Some(format!("/libraries/{id}")),
        "user" => Some(format!("/users/{id}")),
        "post" => Some(format!("/posts/{id}")),
        "live_session" => Some(format!("/live/{id}")),
        "debate" => Some(format!("/debates/{id}")),
        "contribution" => Some(format!("/contributions/{id}")),
        _ => None,
    }
}

/// Admin moderation queue (`/moderation`).
#[component]
pub fn ModerationPage() -> impl IntoView {
    let session = use_session();
    let is_admin = Signal::derive(move || {
        session
            .get()
            .is_some_and(|user| user.role.eq_ignore_ascii_case("admin"))
    });
    let tab: RwSignal<String> = RwSignal::new("reports".to_string());
    view! {
        <section class="moderation-page" data-testid="moderation-page">
            <h1>{move || tr("moderation.title")}</h1>
            <Show
                when=move || is_admin.get()
                fallback=|| view! {
                    <EmptyState message_key="moderation.admin_only" icon="shield" test_id="moderation-admin-only" />
                }
            >
                <div class="feed-tabs" role="tablist" aria-label=move || tr("moderation.title")>
                    {["reports", "appeals", "audit"]
                        .into_iter()
                        .map(|name| {
                            view! {
                                <button
                                    type="button"
                                    class="feed-tab"
                                    role="tab"
                                    aria-selected=move || (tab.get() == name).to_string()
                                    class:active=move || tab.get() == name
                                    data-testid=format!("moderation-tab-{name}")
                                    on:click=move |_| tab.set(name.to_string())
                                >
                                    {move || tr(&format!("moderation.tab.{name}"))}
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
                {move || match tab.get().as_str() {
                    "appeals" => view! { <AppealsQueue /> }.into_any(),
                    "audit" => view! { <AuditTrail /> }.into_any(),
                    _ => view! { <ReportsQueue /> }.into_any(),
                }}
                <SuspendForm />
            </Show>
        </section>
    }
}

#[component]
fn ReportsQueue() -> impl IntoView {
    let items: RwSignal<Vec<ReportItem>> = RwSignal::new(Vec::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let status: RwSignal<String> = RwSignal::new("open".to_string());

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        let status_value = status.get();
        spawn_local(async move {
            let filter = if status_value == "all" {
                None
            } else {
                Some(status_value.as_str())
            };
            match list_moderation_reports_page(filter, token.as_deref()).await {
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

    view! {
        <div data-testid="moderation-reports">
            <label>
                {move || tr("moderation.status_filter")}
                <select
                    data-testid="moderation-status-filter"
                    prop:value=move || status.get()
                    on:change=move |ev| {
                        status.set(event_target_value(&ev));
                        load.run(false);
                    }
                >
                    {["open", "actioned", "dismissed", "all"]
                        .into_iter()
                        .map(|value| {
                            view! {
                                <option value=value>
                                    {move || tr(&format!("moderation.status.{value}"))}
                                </option>
                            }
                        })
                        .collect_view()}
                </select>
            </label>
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error.get().map(|err| {
                    view! {
                        <ErrorState error=err on_retry=Callback::new(move |()| load.run(false)) />
                    }
                })
            }}
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="moderation.reports_empty" icon="flag" />
            </Show>
            <div class="moderation-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <ReportCard item=item on_acted=Callback::new(move |()| load.run(false)) />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="moderation-reports-load-more"
            />
        </div>
    }
}

#[component]
fn ReportCard(item: ReportItem, #[prop(into)] on_acted: Callback<()>) -> impl IntoView {
    let note: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let success: RwSignal<Option<String>> = RwSignal::new(None);
    let report_id = StoredValue::new(item.id.clone());
    let href = target_href(&item.target_kind, &item.target_id);
    let label = target_label(&item.target_kind, &item.target_id);
    let category_key = format!("trust.category.{}", item.category);
    let status_key = format!("moderation.status.{}", item.status);

    let act = Callback::new(move |action: &'static str| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        success.set(None);
        let note_value = note.get();
        spawn_local(async move {
            match act_on_report(&report_id.get_value(), action, note_value.trim()).await {
                Ok(()) => {
                    success.set(Some(tr(&format!("moderation.action_done.{action}"))));
                    on_acted.run(());
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });

    view! {
        <article class="feed-card moderation-card" data-testid="moderation-report">
            <header class="feed-card-header">
                <PersonIdentity user_id=item.reporter_id.clone() name=item.reporter_name.clone() />
                <p class="feed-meta">
                    {move || tr(&category_key)}
                    {" · "}
                    {move || tr(&status_key)}
                    {" · "}
                    <time title=format_datetime_ms(item.created_at)>
                        {format_relative_now_ms(item.created_at)}
                    </time>
                </p>
            </header>
            <p>
                {match href {
                    Some(href) => view! { <a href=href dir="auto">{label}</a> }.into_any(),
                    None => view! { <span dir="auto">{label}</span> }.into_any(),
                }}
            </p>
            {(!item.details.is_empty()).then(|| view! {
                <p dir="auto">{item.details.clone()}</p>
            })}
            {item.claimant_name.clone().map(|name| {
                let contact = item.claimant_contact.clone().unwrap_or_default();
                let work = item.original_work.clone().unwrap_or_default();
                let evidence = item.evidence_url.clone();
                view! {
                    <dl class="inspector-grid" data-testid="moderation-copyright-claim">
                        <div>
                            <dt>{move || tr("trust.claimant_name")}</dt>
                            <dd dir="auto">{name}</dd>
                        </div>
                        <div>
                            <dt>{move || tr("trust.claimant_contact")}</dt>
                            <dd dir="auto">{contact}</dd>
                        </div>
                        <div>
                            <dt>{move || tr("trust.original_work")}</dt>
                            <dd dir="auto">{work}</dd>
                        </div>
                        {evidence.map(|url| {
                            view! {
                                <div>
                                    <dt>{move || tr("trust.evidence_url")}</dt>
                                    <dd>
                                        <a href=url.clone() target="_blank" rel="noopener noreferrer" dir="auto">
                                            {url.clone()}
                                        </a>
                                    </dd>
                                </div>
                            }
                        })}
                    </dl>
                    <p class="hint">{move || tr("trust.copyright_note")}</p>
                }
            })}
            <label>
                {move || tr("moderation.note")}
                <input
                    type="text"
                    data-testid="moderation-note"
                    maxlength=REPORT_DETAILS_MAX_CHARS.to_string()
                    prop:value=move || note.get()
                    on:input=move |ev| note.set(event_target_value(&ev))
                />
            </label>
            <div class="row-actions">
                {report_actions_for(&item.target_kind)
                    .iter()
                    .copied()
                    .map(|action| {
                        view! {
                            <button
                                type="button"
                                class="btn btn-small"
                                data-testid=format!("moderation-action-{action}")
                                disabled=move || pending.get()
                                on:click=move |_| act.run(action)
                            >
                                {move || tr(&format!("moderation.action.{action}"))}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <Show when=move || success.get().is_some() fallback=|| view! { <></> }>
                <p class="success" role="status" data-testid="moderation-action-success">
                    {move || success.get().unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </article>
    }
}

#[component]
fn AppealsQueue() -> impl IntoView {
    let items: RwSignal<Vec<AppealItem>> = RwSignal::new(Vec::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_moderation_appeals_page(Some("open"), token.as_deref()).await {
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

    view! {
        <div data-testid="moderation-appeals">
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error.get().map(|err| {
                    view! {
                        <ErrorState error=err on_retry=Callback::new(move |()| load.run(false)) />
                    }
                })
            }}
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="moderation.appeals_empty" icon="shield" />
            </Show>
            <div class="moderation-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <AppealCard item=item admin=true on_acted=Callback::new(move |()| load.run(false)) />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="moderation-appeals-load-more"
            />
        </div>
    }
}

#[component]
fn AppealCard(
    item: AppealItem,
    admin: bool,
    #[prop(into)] on_acted: Callback<()>,
) -> impl IntoView {
    let note: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let appeal_id = StoredValue::new(item.id.clone());
    let label = target_label(&item.target_kind, &item.target_id);
    let status_key = format!("moderation.appeal_status.{}", item.status);

    let decide = Callback::new(move |approve: bool| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let note_value = note.get();
        spawn_local(async move {
            match decide_appeal(&appeal_id.get_value(), approve, note_value.trim()).await {
                Ok(()) => on_acted.run(()),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });

    view! {
        <article class="feed-card moderation-card" data-testid="moderation-appeal">
            <header class="feed-card-header">
                {match item.appellant_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=item.appellant_id.clone()
                            name=item.appellant_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=item.appellant_id.clone()
                            name=item.appellant_name.clone()
                        />
                    }
                    .into_any(),
                }}
                <p class="feed-meta">
                    {move || tr(&status_key)}
                    {" · "}
                    <time title=format_datetime_ms(item.created_at)>
                        {format_relative_now_ms(item.created_at)}
                    </time>
                </p>
            </header>
            <p dir="auto">{label}</p>
            <p dir="auto">{item.reason.clone()}</p>
            {(!item.decision_note.is_empty()).then(|| view! {
                <p class="hint" dir="auto">{item.decision_note.clone()}</p>
            })}
            <Show when=move || admin fallback=|| view! { <></> }>
                <label>
                    {move || tr("moderation.note")}
                    <input
                        type="text"
                        data-testid="appeal-decision-note"
                        maxlength=REPORT_DETAILS_MAX_CHARS.to_string()
                        prop:value=move || note.get()
                        on:input=move |ev| note.set(event_target_value(&ev))
                    />
                </label>
                <div class="row-actions">
                    <button
                        type="button"
                        class="btn btn-primary btn-small"
                        data-testid="appeal-approve"
                        disabled=move || pending.get()
                        on:click=move |_| decide.run(true)
                    >
                        {move || tr("moderation.appeal_approve")}
                    </button>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="appeal-reject"
                        disabled=move || pending.get()
                        on:click=move |_| decide.run(false)
                    >
                        {move || tr("moderation.appeal_reject")}
                    </button>
                </div>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </article>
    }
}

#[component]
fn AuditTrail() -> impl IntoView {
    let items: RwSignal<Vec<ModerationActionItem>> = RwSignal::new(Vec::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_moderation_actions_page(token.as_deref()).await {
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

    view! {
        <div data-testid="moderation-audit">
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error.get().map(|err| {
                    view! {
                        <ErrorState error=err on_retry=Callback::new(move |()| load.run(false)) />
                    }
                })
            }}
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="moderation.audit_empty" icon="activity" />
            </Show>
            <ul class="moderation-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let action_key = format!("moderation.action.{}", item.action);
                        let label = target_label(&item.target_kind, &item.target_id);
                        view! {
                            <li class="feed-card moderation-card" data-testid="moderation-audit-item">
                                <PersonIdentity
                                    user_id=item.moderator_id.clone()
                                    name=item.moderator_name.clone()
                                />
                                <p class="feed-meta">
                                    {move || tr(&action_key)}
                                    {" · "}
                                    <span dir="auto">{label}</span>
                                    {" · "}
                                    <time title=format_datetime_ms(item.created_at)>
                                        {format_relative_now_ms(item.created_at)}
                                    </time>
                                </p>
                                {(!item.note.is_empty()).then(|| view! {
                                    <p dir="auto">{item.note.clone()}</p>
                                })}
                            </li>
                        }
                    }
                </For>
            </ul>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="moderation-audit-load-more"
            />
        </div>
    }
}

/// Suspend / unsuspend an account by user id (admin).
#[component]
fn SuspendForm() -> impl IntoView {
    let user_id: RwSignal<String> = RwSignal::new(String::new());
    let note: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let success: RwSignal<Option<&'static str>> = RwSignal::new(None);

    let run = Callback::new(move |suspend: bool| {
        let target = user_id.get();
        if target.trim().is_empty() || pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        success.set(None);
        let note_value = note.get();
        spawn_local(async move {
            let result = if suspend {
                suspend_user(target.trim(), note_value.trim()).await
            } else {
                unsuspend_user(target.trim()).await
            };
            match result {
                Ok(()) => success.set(Some(if suspend {
                    "moderation.suspended"
                } else {
                    "moderation.unsuspended"
                })),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });

    view! {
        <section class="content-section feed-card" data-testid="moderation-suspend">
            <h2>{move || tr("moderation.suspend_title")}</h2>
            <label>
                {move || tr("moderation.user_id")}
                <input
                    type="text"
                    data-testid="suspend-user-id"
                    prop:value=move || user_id.get()
                    on:input=move |ev| user_id.set(event_target_value(&ev))
                />
            </label>
            <label>
                {move || tr("moderation.note")}
                <input
                    type="text"
                    maxlength=REPORT_DETAILS_MAX_CHARS.to_string()
                    prop:value=move || note.get()
                    on:input=move |ev| note.set(event_target_value(&ev))
                />
            </label>
            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="suspend-submit"
                    disabled=move || pending.get() || user_id.get().trim().is_empty()
                    on:click=move |_| run.run(true)
                >
                    {move || tr("moderation.action.suspend")}
                </button>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="unsuspend-submit"
                    disabled=move || pending.get() || user_id.get().trim().is_empty()
                    on:click=move |_| run.run(false)
                >
                    {move || tr("moderation.action.unsuspend")}
                </button>
            </div>
            <Show when=move || success.get().is_some() fallback=|| view! { <></> }>
                <p class="success" role="status" data-testid="suspend-success">
                    {move || success.get().map(tr).unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </section>
    }
}

/// The reporter's own reports (`/reports`).
#[component]
pub fn MyReportsPage() -> impl IntoView {
    let items: RwSignal<Vec<ReportItem>> = RwSignal::new(Vec::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_my_reports_page(token.as_deref()).await {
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

    view! {
        <section class="moderation-page" data-testid="my-reports-page">
            <h1>{move || tr("trust.my_reports")}</h1>
            <p>
                <a class="btn btn-small" href="/appeals">{move || tr("moderation.my_appeals")}</a>
            </p>
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error.get().map(|err| {
                    view! {
                        <ErrorState error=err on_retry=Callback::new(move |()| load.run(false)) />
                    }
                })
            }}
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="trust.my_reports_empty" icon="flag" />
            </Show>
            <div class="moderation-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let category_key = format!("trust.category.{}", item.category);
                        let status_key = format!("moderation.status.{}", item.status);
                        let label = target_label(&item.target_kind, &item.target_id);
                        view! {
                            <article class="feed-card moderation-card" data-testid="my-report">
                                <p class="feed-meta">
                                    {move || tr(&category_key)}
                                    {" · "}
                                    {move || tr(&status_key)}
                                    {" · "}
                                    <time title=format_datetime_ms(item.created_at)>
                                        {format_relative_now_ms(item.created_at)}
                                    </time>
                                </p>
                                <p dir="auto">{label}</p>
                                {(!item.details.is_empty()).then(|| view! {
                                    <p dir="auto">{item.details.clone()}</p>
                                })}
                                {(!item.resolution_note.is_empty()).then(|| view! {
                                    <p class="hint" dir="auto">{item.resolution_note.clone()}</p>
                                })}
                            </article>
                        }
                    }
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="my-reports-load-more"
            />
        </section>
    }
}

/// Appeals (`/appeals`): file an appeal against a moderation
/// outcome on your own content/account, and track its decision.
#[component]
pub fn AppealsPage() -> impl IntoView {
    let items: RwSignal<Vec<AppealItem>> = RwSignal::new(Vec::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let target_kind: RwSignal<String> = RwSignal::new("file".to_string());
    let target_id: RwSignal<String> = RwSignal::new(String::new());
    let reason: RwSignal<String> = RwSignal::new(String::new());
    let submitting: RwSignal<bool> = RwSignal::new(false);
    let submit_error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let submitted: RwSignal<bool> = RwSignal::new(false);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_my_appeals_page(token.as_deref()).await {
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

    let submit = move |_| {
        if submitting.get() || target_id.get().trim().is_empty() || reason.get().trim().is_empty() {
            return;
        }
        submitting.set(true);
        submit_error.set(None);
        submitted.set(false);
        let kind = target_kind.get();
        let id = target_id.get();
        let text = reason.get();
        spawn_local(async move {
            match create_appeal(&kind, id.trim(), text.trim()).await {
                Ok(_) => {
                    submitted.set(true);
                    target_id.set(String::new());
                    reason.set(String::new());
                    load.run(false);
                }
                Err(err) => submit_error.set(Some(err)),
            }
            submitting.set(false);
        });
    };

    view! {
        <section class="moderation-page" data-testid="appeals-page">
            <h1>{move || tr("moderation.my_appeals")}</h1>
            <p class="hint">{move || tr("moderation.appeal_hint")}</p>
            <form
                class="feed-card appeal-form"
                data-testid="appeal-form"
                on:submit=move |ev| ev.prevent_default()
            >
                <label>
                    {move || tr("moderation.appeal_target_kind")}
                    <select
                        data-testid="appeal-target-kind"
                        prop:value=move || target_kind.get()
                        on:change=move |ev| target_kind.set(event_target_value(&ev))
                    >
                        {APPEAL_TARGET_KINDS
                            .into_iter()
                            .map(|kind| {
                                view! {
                                    <option value=kind>
                                        {move || tr(&format!("moderation.target_kind.{kind}"))}
                                    </option>
                                }
                            })
                            .collect_view()}
                    </select>
                </label>
                <label>
                    {move || tr("moderation.appeal_target_id")}
                    <input
                        type="text"
                        required
                        data-testid="appeal-target-id"
                        prop:value=move || target_id.get()
                        on:input=move |ev| target_id.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    {move || tr("moderation.appeal_reason")}
                    <textarea
                        rows="3"
                        dir="auto"
                        required
                        data-testid="appeal-reason"
                        maxlength=REPORT_DETAILS_MAX_CHARS.to_string()
                        prop:value=move || reason.get()
                        on:input=move |ev| reason.set(event_target_value(&ev))
                    ></textarea>
                </label>
                <button
                    type="submit"
                    class="btn btn-primary"
                    data-testid="appeal-submit"
                    disabled=move || {
                        submitting.get()
                            || target_id.get().trim().is_empty()
                            || reason.get().trim().is_empty()
                    }
                    on:click=submit
                >
                    {move || tr("moderation.appeal_submit")}
                </button>
                <Show when=move || submitted.get() fallback=|| view! { <></> }>
                    <p class="success" role="status" data-testid="appeal-submitted">
                        {move || tr("moderation.appeal_submitted")}
                    </p>
                </Show>
                <Show when=move || submit_error.get().is_some() fallback=|| view! { <></> }>
                    <p class="error" role="alert">
                        {move || submit_error.get().map(|err| err.message()).unwrap_or_default()}
                    </p>
                </Show>
            </form>
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error.get().map(|err| {
                    view! {
                        <ErrorState error=err on_retry=Callback::new(move |()| load.run(false)) />
                    }
                })
            }}
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="moderation.my_appeals_empty" icon="shield" />
            </Show>
            <div class="moderation-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <AppealCard item=item admin=false on_acted=Callback::new(move |()| {}) />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="my-appeals-load-more"
            />
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::report_actions_for;

    #[test]
    fn report_actions_match_backend_matrix() {
        assert_eq!(
            report_actions_for("post"),
            ["dismiss", "remove", "restore"].as_slice()
        );
        assert_eq!(
            report_actions_for("user"),
            ["dismiss", "suspend", "unsuspend"].as_slice()
        );
        for kind in ["file", "folder", "library", "post_comment", "comment"] {
            assert!(
                report_actions_for(kind).contains(&"restrict"),
                "{kind} supports restrict"
            );
            assert!(
                !report_actions_for(kind).contains(&"suspend"),
                "{kind} must not offer suspend"
            );
        }
    }
}
