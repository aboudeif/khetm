//! Notifications page (`/notifications`, §2.15): every kind the
//! backend emits (16), read/unread state, cursor load-more,
//! mark-read / mark-all-read, and navigation that respects
//! revoked access — when `target_accessible` is false the
//! server withholds `navigation_path` and the item explains
//! itself instead of linking into content the user may no
//! longer reach. Preferences live in Settings (linked here).

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, NotificationItem, list_notifications, mark_all_notifications_read,
    mark_notification_read,
};
use crate::components::nav::notification_text;
use crate::components::social::ActorAvatar;
use crate::components::states::{EmptyState, ErrorState, LoadMore, LoadingState};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::tr;

#[component]
pub fn NotificationsPage() -> impl IntoView {
    let items: RwSignal<Vec<NotificationItem>> = RwSignal::new(Vec::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let action_error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let navigate = use_navigate();

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_notifications(token.as_deref()).await {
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

    let mark_all = move |_| {
        action_error.set(None);
        spawn_local(async move {
            match mark_all_notifications_read().await {
                Ok(()) => items.update(|list| {
                    for item in list.iter_mut() {
                        item.is_read = true;
                    }
                }),
                Err(err) => action_error.set(Some(err)),
            }
        });
    };

    let open_item = {
        let navigate = navigate.clone();
        Callback::new(move |item: NotificationItem| {
            let id = item.id.clone();
            if !item.is_read {
                spawn_local(async move {
                    if mark_notification_read(&id).await.is_ok() {
                        items.update(|list| {
                            if let Some(found) = list.iter_mut().find(|entry| entry.id == id) {
                                found.is_read = true;
                            }
                        });
                    }
                });
            }
            // Revoked access never navigates to the target.
            if item.target_accessible
                && let Some(path) = item.navigation_path.clone()
            {
                navigate(&path, Default::default());
            }
        })
    };

    view! {
        <section class="notifications-page" data-testid="notifications-page">
            <div class="page-header">
                <h1>{move || tr("notifications.title")}</h1>
                <div class="row-actions">
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="notifications-mark-all"
                        on:click=mark_all
                    >
                        {move || tr("notifications.mark_all_read")}
                    </button>
                    <a class="btn btn-small" href="/settings?tab=notifications">
                        {move || tr("notifications.preferences")}
                    </a>
                </div>
            </div>
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error
                    .get()
                    .map(|err| {
                        view! {
                            <ErrorState
                                error=err
                                on_retry=Callback::new(move |()| load.run(false))
                            />
                        }
                    })
            }}
            <Show when=move || action_error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || action_error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="notifications.empty" icon="bell" />
            </Show>
            <ul class="notification-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let click_item = item.clone();
                        let text = notification_text(&item);
                        let actor_name = item.actor_name.clone().unwrap_or_default();
                        let avatar = item.actor_avatar_url.clone();
                        let accessible = item.target_accessible;
                        let unread = !item.is_read;
                        view! {
                            <li
                                class="notification-item feed-card"
                                class:unread=unread
                                data-testid="notification-item"
                            >
                                <ActorAvatar name=actor_name avatar_url=avatar />
                                <div class="notification-main">
                                    <p dir="auto">{text}</p>
                                    <p class="feed-meta">
                                        <time title=format_datetime_ms(item.created_at)>
                                            {format_relative_now_ms(item.created_at)}
                                        </time>
                                        {unread.then(|| {
                                            view! {
                                                {" · "}
                                                <span data-testid="notification-unread">
                                                    {move || tr("notifications.unread")}
                                                </span>
                                            }
                                        })}
                                    </p>
                                    <Show when=move || !accessible fallback=|| view! { <></> }>
                                        <p class="hint" data-testid="notification-unavailable">
                                            {move || tr("notifications.unavailable")}
                                        </p>
                                    </Show>
                                </div>
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    data-testid="notification-open"
                                    disabled=!accessible
                                    on:click=move |_| open_item.run(click_item.clone())
                                >
                                    {move || tr("notifications.open")}
                                </button>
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
                test_id="notifications-load-more"
            />
        </section>
    }
}
