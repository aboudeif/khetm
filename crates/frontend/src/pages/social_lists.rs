//! Live, Debates and Contributions listing pages (`/live`,
//! `/debates`, `/contributions`) — Phase UI-1.
//!
//! Decision (UI-1, documented in `docs/implementation/ui-audit.md`):
//! the primary navigation names these destinations, and the backend
//! already exposes visibility-filtered list endpoints, so the least
//! destructive option is simple **real** listing pages on those
//! endpoints instead of placeholder links or deferring the nav
//! entries. Detail pages, join/leave, arguments, messages and
//! contribution workflows remain Phase UI-5; nothing here is a mock
//! or decorative control. Live sessions expose only the external
//! join URL the backend returns, labelled as external — there is no
//! in-platform streaming to represent.
//!
//! Authorization is the server's; these pages only render what the
//! API returns.

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionItem, DebateItem, LiveSessionItem, list_contributions, list_debates,
    list_live_sessions,
};
use crate::components::icons::Icon;
use crate::format::format_datetime_ms;
use crate::i18n::{tr, tr_params};

/// Shared page header: icon, title, subtitle.
#[component]
fn ListHeader(
    icon: &'static str,
    title_key: &'static str,
    subtitle_key: &'static str,
) -> impl IntoView {
    view! {
        <div class="page-header-row">
            <div class="page-header-title">
                <span class="page-title-icon" aria-hidden="true">
                    <Icon kind=icon />
                </span>
                <div>
                    <h1>{move || tr(title_key)}</h1>
                    <p class="page-subtitle">{move || tr(subtitle_key)}</p>
                </div>
            </div>
        </div>
    }
}

/// Loading / error (with retry) / empty states shared by the three
/// listing pages. `is_empty` is evaluated reactively by the caller.
#[component]
fn ListStates(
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
                <button type="button" class="btn" on:click=move |_| on_retry.run(())>
                    {move || tr("common.retry")}
                </button>
            </div>
        </Show>
        <Show
            when=move || !loading.get() && error.get().is_none() && is_empty.get()
            fallback=|| view! { <></> }
        >
            <div class="empty-state-card">
                <p>{move || tr(empty_key)}</p>
            </div>
        </Show>
    }
}

/// Live sessions listing (`/live`).
#[component]
pub fn LivePage() -> impl IntoView {
    let items: RwSignal<Vec<LiveSessionItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<()> = Callback::new(move |()| {
        loading.set(true);
        spawn_local(async move {
            match list_live_sessions().await {
                Ok(found) => {
                    error.set(None);
                    items.set(found);
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(());

    view! {
        <section class="social-list-page" data-testid="live-page">
            <ListHeader icon="live" title_key="live.title" subtitle_key="live.subtitle" />
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="live.empty"
                on_retry=load
            />
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let host_href = format!("/users/{}", item.host_id);
                        let is_live = item.status == "live";
                        let status_key = format!("live.status.{}", item.status);
                        let viewers = item.viewer_count.to_string();
                        let scheduled = item
                            .scheduled_at
                            .filter(|_| item.status == "scheduled")
                            .map(format_datetime_ms);
                        view! {
                            <article class="feed-card" data-testid="live-card">
                                <p class="feed-card-line">
                                    {if is_live {
                                        view! {
                                            <span class="live-badge">{tr("feed.live_badge")}</span>
                                        }
                                        .into_any()
                                    } else {
                                        view! {
                                            <span class="feed-kind-chip">{tr(&status_key)}</span>
                                        }
                                        .into_any()
                                    }}
                                    <strong dir="auto">{item.title.clone()}</strong>
                                </p>
                                {(!item.description.is_empty()).then(|| {
                                    view! {
                                        <p class="feed-meta" dir="auto">
                                            {item.description.clone()}
                                        </p>
                                    }
                                })}
                                <p class="feed-meta">
                                    <a href=host_href dir="auto">{item.host_name.clone()}</a>
                                    {" · "}
                                    {tr_params(
                                        "live.viewers_count",
                                        &[("count", viewers.as_str())],
                                    )}
                                    {scheduled.map(|when| {
                                        view! {
                                            {" · "}
                                            {tr_params(
                                                "live.scheduled_for",
                                                &[("date", when.as_str())],
                                            )}
                                        }
                                    })}
                                </p>
                                {item.join_url.clone().map(|url| {
                                    view! {
                                        <p class="feed-meta">
                                            <a
                                                href=url
                                                target="_blank"
                                                rel="noopener noreferrer"
                                            >
                                                {tr("live.external_join")}
                                                {" "}
                                                <Icon kind="external-link" />
                                            </a>
                                        </p>
                                    }
                                })}
                            </article>
                        }
                    }
                </For>
            </div>
        </section>
    }
}

/// Debates listing (`/debates`).
#[component]
pub fn DebatesPage() -> impl IntoView {
    let items: RwSignal<Vec<DebateItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<()> = Callback::new(move |()| {
        loading.set(true);
        spawn_local(async move {
            match list_debates().await {
                Ok(found) => {
                    error.set(None);
                    items.set(found);
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(());

    view! {
        <section class="social-list-page" data-testid="debates-page">
            <ListHeader icon="comments" title_key="debates.title" subtitle_key="debates.subtitle" />
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="debates.empty"
                on_retry=load
            />
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let creator_href = format!("/users/{}", item.creator_id);
                        let status_key = format!("debates.status.{}", item.status);
                        let participants = item.participant_count.to_string();
                        let arguments = item.argument_count.to_string();
                        view! {
                            <article class="feed-card" data-testid="debate-card">
                                <p class="feed-card-line">
                                    <span class="debate-chip">{tr(&status_key)}</span>
                                    <strong dir="auto">{item.title.clone()}</strong>
                                </p>
                                {(!item.description.is_empty()).then(|| {
                                    view! {
                                        <p class="feed-meta" dir="auto">
                                            {item.description.clone()}
                                        </p>
                                    }
                                })}
                                <p class="feed-meta">
                                    <a href=creator_href dir="auto">
                                        {item.creator_name.clone()}
                                    </a>
                                    {" · "}
                                    {tr_params(
                                        "debates.meta",
                                        &[
                                            ("participants", participants.as_str()),
                                            ("arguments", arguments.as_str()),
                                        ],
                                    )}
                                </p>
                            </article>
                        }
                    }
                </For>
            </div>
        </section>
    }
}

/// Contributions listing (`/contributions`). Provenance is shown
/// exactly as declared; a contribution never implies ownership of
/// the original work.
#[component]
pub fn ContributionsPage() -> impl IntoView {
    let items: RwSignal<Vec<ContributionItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<()> = Callback::new(move |()| {
        loading.set(true);
        spawn_local(async move {
            match list_contributions().await {
                Ok(found) => {
                    error.set(None);
                    items.set(found);
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(());

    view! {
        <section class="social-list-page" data-testid="contributions-page">
            <ListHeader
                icon="heart"
                title_key="contributions.title"
                subtitle_key="contributions.subtitle"
            />
            <ListStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="contributions.empty"
                on_retry=load
            />
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let author_href = format!("/users/{}", item.author_id);
                        let kind_key = format!("contributions.kind.{}", item.kind);
                        let author = item.author_name.clone();
                        view! {
                            <article class="feed-card" data-testid="contribution-card">
                                <p class="feed-card-line">
                                    <span class="contribution-chip">{tr(&kind_key)}</span>
                                    <strong dir="auto">{item.title.clone()}</strong>
                                </p>
                                {(!item.body.is_empty()).then(|| {
                                    view! {
                                        <p class="feed-meta" dir="auto">{item.body.clone()}</p>
                                    }
                                })}
                                <p class="feed-meta">
                                    <a href=author_href dir="auto">{author}</a>
                                    {(!item.original_author.is_empty()).then(|| {
                                        let original = item.original_author.clone();
                                        view! {
                                            {" · "}
                                            <span dir="auto">
                                                {tr_params(
                                                    "contributions.original_author",
                                                    &[("name", original.as_str())],
                                                )}
                                            </span>
                                        }
                                    })}
                                </p>
                                {(!item.source_note.is_empty()).then(|| {
                                    view! {
                                        <p class="feed-meta" dir="auto">
                                            {item.source_note.clone()}
                                        </p>
                                    }
                                })}
                            </article>
                        }
                    }
                </For>
            </div>
        </section>
    }
}
