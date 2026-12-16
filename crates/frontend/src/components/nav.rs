//! Application shell navigation (Phase UI-1): persistent sidebar
//! organized around Khetm's identity — primary Home / Discover /
//! Libraries / My Files / Live / Debates / Contributions, secondary
//! file utilities below — top global header, mobile bottom
//! navigation + drawer, notifications popover, keyboard-shortcuts
//! help modal, and account menu. Live/Debates/Contributions link to
//! real listing pages on the existing list endpoints (detail pages
//! are Phase UI-5); no placeholder controls.
//!
//! Exclusions enforced by design: no Upgrade Plan, Free Plan badge,
//! or Desktop App Download cards/CTAs appear anywhere in the sidebar,
//! header, or account menu. Storage shows factual server usage vs
//! the effective cap (`GET /api/v1/storage/usage` — `total_bytes` is
//! the real default 100 GB cap (FL-57) or the user's override).

use leptos::prelude::*;
use leptos_router::components::A;
use leptos_router::hooks::use_navigate;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    NotificationItem, StorageUsage, get_storage_usage, get_unread_notification_count,
    list_notifications, logout, mark_all_notifications_read, mark_notification_read,
    persist_preferences, use_session,
};
use crate::click_outside::use_click_outside;
use crate::components::icons::{Icon, Logo};
use crate::components::search::SearchBox;
use crate::constants::PERCENT_SCALE;
use crate::dom::focus_element_by_id;
use crate::format::{format_short_date_ms, format_size};
use crate::i18n::{available_locales, set_locale, tr, tr_params, use_locale};
use crate::theme::{Theme, set_theme, use_theme};

/// Counter signal that features bump after mutations (upload, delete,
/// restore) so the sidebar storage summary stays live.
#[derive(Clone, Copy)]
pub struct StorageRefreshContext(pub RwSignal<u64>);

pub fn provide_storage_refresh() -> StorageRefreshContext {
    let ctx = StorageRefreshContext(RwSignal::new(0));
    provide_context(ctx);
    ctx
}

pub fn use_storage_refresh() -> Option<StorageRefreshContext> {
    use_context::<StorageRefreshContext>()
}

fn initials_for(email: &str, display_name: Option<&str>) -> String {
    let source = display_name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(email);
    let mut chars = source.chars().filter(|ch| ch.is_alphanumeric());
    let first = chars.next().unwrap_or('?');
    first.to_uppercase().to_string()
}

/// Account avatar (review-fix round item 10): the uploaded
/// photo when the user has one, else the initial-letter fallback.
/// The image hides itself on a load error (e.g. the avatar was
/// deleted) so a broken image never shows.
#[component]
pub fn UserAvatar(
    avatar_url: Option<String>,
    display_name: Option<String>,
    email: String,
    #[prop(optional)] size: &'static str,
) -> impl IntoView {
    let broken: RwSignal<bool> = RwSignal::new(false);
    let size = if size.is_empty() { "medium" } else { size };
    let initials = initials_for(&email, display_name.as_deref());
    let has_avatar = avatar_url.is_some();
    let url = avatar_url.unwrap_or_default();
    view! {
        <span class=format!("account-avatar account-avatar-{size}")>
            <Show when=move || has_avatar && !broken.get() fallback=move || view! { <span class="account-avatar-initials">{initials.clone()}</span> }>
                <img class="account-avatar-img" src=url.clone() alt="" on:error=move |_| broken.set(true) />
            </Show>
        </span>
    }
}

/// Launcher grid items (review-fix round item 14): the 3×3 apps
/// grid from the reference — label key, icon, destination. No
/// Recent tile (Recent lives in empty search now).
const LAUNCHER_ITEMS: [(&str, &str, &str); 9] = [
    ("nav.files", "folder", "/files"),
    ("nav.images", "image", "/images"),
    ("nav.music", "audio", "/music"),
    ("nav.videos", "video", "/videos"),
    ("nav.activity", "activity", "/activity"),
    ("files.favorites_title", "star", "/favorites"),
    ("nav.settings", "gear", "/settings"),
    ("settings.storage", "storage", "/settings?tab=storage"),
    ("nav.shared_with_me", "share", "/shared-with-me"),
];

/// Localized text for one notification (all 16 kinds). Shared
/// by the header popover and the notifications page.
pub fn notification_text(item: &NotificationItem) -> String {
    if !item.target_accessible {
        return tr("notifications.unavailable");
    }
    let file = item.file_name.as_deref().unwrap_or("");
    let actor = item.actor_name.as_deref().unwrap_or("");
    match item.kind.as_str() {
        "comment.reply" => tr_params("notifications.reply", &[("file", file)]),
        "comment.mention" => tr_params("notifications.mention", &[("file", file)]),
        // FL-22: a granted share names the shared file/folder
        // (the server falls back to the folder name when the grant
        // is on a folder).
        "share.granted" => tr_params("notifications.share_granted", &[("file", file)]),
        "comment.top_level" => tr_params("notifications.top_level", &[("file", file)]),
        kind => {
            let key = format!("notifications.text_{}", kind.replace('.', "_"));
            tr_params(&key, &[("actor", actor), ("file", file)])
        }
    }
}

/// Persistent sidebar + global header rendered on every authenticated route.
#[component]
pub fn Nav() -> AnyView {
    let locale = use_locale();
    let theme = use_theme();
    let session = use_session();
    let navigate = use_navigate();
    let navigate_for_launcher = navigate.clone();
    let navigate_to = Callback::new(move |dest: String| {
        navigate_for_launcher(&dest, Default::default());
    });
    let storage_refresh = use_storage_refresh();
    // Anonymous public browsing (§2.4): private destinations and
    // account controls render only for a signed-in user; the
    // public social destinations stay visible to everyone.
    let signed_in = Signal::derive(move || session.get().is_some());
    let is_admin = Signal::derive(move || {
        session
            .get()
            .is_some_and(|user| user.role.eq_ignore_ascii_case("admin"))
    });

    let menu_open: RwSignal<bool> = RwSignal::new(false);
    let notif_open: RwSignal<bool> = RwSignal::new(false);
    let help_open: RwSignal<bool> = RwSignal::new(false);
    // UI-6: move focus into the help dialog when it opens (the
    // autofocus attribute does not fire for dynamically inserted
    // elements). Deferred a tick so the dialog is in the DOM.
    Effect::new(move |_| {
        if help_open.get() {
            spawn_local(async move {
                crate::api::sleep_ms(0).await;
                focus_element_by_id("help-dialog-close");
            });
        }
    });
    let mobile_nav_open: RwSignal<bool> = RwSignal::new(false);
    // Review-fix round item 14: the header grid icon opens
    // the apps launcher (3×3 grid) — the FL-50 Recent menu is
    // gone; Recent lives in empty search now.
    let launcher_open: RwSignal<bool> = RwSignal::new(false);

    let storage: RwSignal<Option<StorageUsage>> = RwSignal::new(None);
    let unread_count: RwSignal<u64> = RwSignal::new(0);
    let notifications: RwSignal<Vec<NotificationItem>> = RwSignal::new(Vec::new());
    let notif_loading: RwSignal<bool> = RwSignal::new(false);

    // FL-51: every header popover closes when clicking anywhere
    // outside it (the header `on:click` only covers clicks inside
    // the header).
    use_click_outside(
        menu_open.into(),
        &[".settings-menu-wrap"],
        Callback::new(move |_| menu_open.set(false)),
    );
    use_click_outside(
        notif_open.into(),
        &[".notif-menu-wrap"],
        Callback::new(move |_| notif_open.set(false)),
    );
    use_click_outside(
        launcher_open.into(),
        &[".launcher-menu-wrap"],
        Callback::new(move |_| launcher_open.set(false)),
    );

    // Load factual storage usage and unread notifications whenever session
    // becomes available or storage_refresh ticks.
    Effect::new(move |_| {
        let _tick = storage_refresh.map(|ctx| ctx.0.get()).unwrap_or(0);
        if session.get().is_some() {
            spawn_local(async move {
                if let Ok(usage) = get_storage_usage().await {
                    storage.set(Some(usage));
                }
                if let Ok(count) = get_unread_notification_count().await {
                    unread_count.set(count);
                }
            });
        }
    });

    // Escape closes the mobile drawer wherever focus is (the aside's
    // own keydown handler only fires when focus is inside it, but
    // opening via the hamburger/bottom-nav leaves focus outside).
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::JsCast;
        use wasm_bindgen::closure::Closure;

        if let Some(window) = web_sys::window() {
            let listener = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                move |ev: web_sys::KeyboardEvent| {
                    if ev.key() == "Escape" {
                        mobile_nav_open.set(false);
                        // UI-6: same for the help dialog — focus
                        // stays on the opener button, so the
                        // dialog's own keydown never sees Escape.
                        help_open.set(false);
                    }
                },
            );
            let _ = window
                .add_event_listener_with_callback("keydown", listener.as_ref().unchecked_ref());
            listener.forget();
        }
    }

    let close_all = move |_| {
        menu_open.set(false);
        notif_open.set(false);
        launcher_open.set(false);
    };

    let toggle_menu = move |ev: leptos::ev::MouseEvent| {
        ev.stop_propagation();
        notif_open.set(false);
        launcher_open.set(false);
        menu_open.update(|open| *open = !*open);
    };

    let toggle_notif = move |ev: leptos::ev::MouseEvent| {
        ev.stop_propagation();
        menu_open.set(false);
        launcher_open.set(false);
        let will_open = !notif_open.get();
        notif_open.set(will_open);
        if will_open {
            notif_loading.set(true);
            spawn_local(async move {
                if let Ok(list) = list_notifications(None).await {
                    notifications.set(list.items);
                }
                if let Ok(count) = get_unread_notification_count().await {
                    unread_count.set(count);
                }
                notif_loading.set(false);
            });
        }
    };

    let mark_all_read = move |_| {
        spawn_local(async move {
            if mark_all_notifications_read().await.is_ok() {
                unread_count.set(0);
                notifications.update(|items| {
                    for item in items.iter_mut() {
                        item.is_read = true;
                    }
                });
            }
        });
    };

    let open_notification = {
        let navigate = navigate.clone();
        Callback::new(move |item: NotificationItem| {
            let id = item.id.clone();
            let file_id = item.file_id.clone().unwrap_or_default();
            let folder_id = item.folder_id.clone();
            let navigation_path = item.navigation_path.clone();
            let target_accessible = item.target_accessible;
            let was_read = item.is_read;
            notif_open.set(false);
            if !was_read {
                spawn_local(async move {
                    if mark_notification_read(&id).await.is_ok() {
                        unread_count.update(|c| *c = c.saturating_sub(1));
                    }
                });
            }
            // FL-22: a grant on a folder opens the folder itself
            // (the notification carries `folder_id` for folder grants).
            // Server-provided navigation wins; revoked access
            // (target_accessible = false) never navigates to it.
            let dest = if target_accessible {
                if let Some(path) = navigation_path {
                    path
                } else if let Some(folder) = folder_id {
                    format!("/folders/{folder}")
                } else if file_id.is_empty() {
                    "/files".to_string()
                } else {
                    format!("/files?select={}", crate::api::url_encode(&file_id))
                }
            } else {
                // Revoked access: stay on the notifications page,
                // which explains the content is unavailable.
                "/notifications".to_string()
            };
            navigate(&dest, Default::default());
        })
    };

    let do_logout = move |_| {
        menu_open.set(false);
        spawn_local(async move {
            let _ = logout().await;
            session.set(None);
            if let Some(window) = web_sys::window() {
                let _ = window.location().set_href("/login");
            }
        });
    };

    view! {
        <>
        {view! {
        <aside
            class="app-sidebar"
            data-testid="app-sidebar"
            class:mobile-open=move || mobile_nav_open.get()
            on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                // FL-11: Escape closes the drawer (the close button
                // is removed; backdrop + nav-link clicks also close).
                if ev.key() == "Escape" {
                    mobile_nav_open.set(false);
                }
            }
        >
            <div class="sidebar-top">
                <A href="/home" attr:class="brand" on:click=move |_| mobile_nav_open.set(false)>
                    <Logo />
                    <span>{move || tr("app.title")}</span>
                </A>
                <button
                    type="button"
                    class="btn btn-icon drawer-close-btn"
                    data-testid="drawer-close"
                    aria-label=move || tr("common.close")
                    on:click=move |_| mobile_nav_open.set(false)
                >
                    <Icon kind="close" />
                </button>
            </div>

            <nav
                class="sidebar-nav sidebar-nav-primary"
                data-testid="primary-nav"
                aria-label=move || tr("nav.primary_label")
            >
                <ul class="nav-links" on:click=move |_| mobile_nav_open.set(false)>
                    <li>
                        <A href="/home" attr:data-testid="nav-home" attr:aria-label=move || tr("nav.home")>
                            <Icon kind="home" />
                            <span>{move || tr("nav.home")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/search" attr:data-testid="nav-discover" attr:aria-label=move || tr("nav.discover")>
                            <Icon kind="compass" />
                            <span>{move || tr("nav.discover")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/libraries" attr:data-testid="nav-libraries" attr:aria-label=move || tr("nav.libraries")>
                            <Icon kind="library" />
                            <span>{move || tr("nav.libraries")}</span>
                        </A>
                    </li>
                    <Show when=move || signed_in.get() fallback=|| view! { <></> }>
                    <li>
                        <A href="/files" attr:data-testid="nav-my-files" attr:aria-label=move || tr("nav.my_files")>
                            <Icon kind="folder" />
                            <span>{move || tr("nav.my_files")}</span>
                        </A>
                    </li>
                    </Show>
                    <li>
                        <A href="/live" attr:data-testid="nav-live" attr:aria-label=move || tr("nav.live")>
                            <Icon kind="live" />
                            <span>{move || tr("nav.live")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/debates" attr:data-testid="nav-debates" attr:aria-label=move || tr("nav.debates")>
                            <Icon kind="comments" />
                            <span>{move || tr("nav.debates")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/contributions" attr:data-testid="nav-contributions" attr:aria-label=move || tr("nav.contributions")>
                            <Icon kind="heart" />
                            <span>{move || tr("nav.contributions")}</span>
                        </A>
                    </li>
                </ul>
            </nav>

            <Show when=move || signed_in.get() fallback=|| view! { <></> }>
            <nav
                class="sidebar-nav sidebar-nav-secondary"
                data-testid="secondary-nav"
                aria-label=move || tr("nav.secondary_label")
            >
                <h2 class="nav-section-heading">{move || tr("nav.more")}</h2>
                <ul class="nav-links nav-links-secondary" on:click=move |_| mobile_nav_open.set(false)>
                    <li>
                        <A href="/activity" attr:data-testid="nav-activity" attr:aria-label=move || tr("nav.activity")>
                            <Icon kind="activity" />
                            <span>{move || tr("nav.activity")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/favorites" attr:data-testid="nav-favorites" attr:aria-label=move || tr("files.favorites_title")>
                            <Icon kind="star" />
                            <span>{move || tr("files.favorites_title")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/shared-with-me" attr:data-testid="nav-shared" attr:aria-label=move || tr("nav.shared_with_me")>
                            <Icon kind="share" />
                            <span>{move || tr("nav.shared_with_me")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/recent" attr:data-testid="nav-recent" attr:aria-label=move || tr("nav.recent")>
                            <Icon kind="clock" />
                            <span>{move || tr("nav.recent")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/documents" attr:data-testid="nav-documents" attr:aria-label=move || tr("nav.documents")>
                            <Icon kind="file" />
                            <span>{move || tr("nav.documents")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/images" attr:data-testid="nav-images" attr:aria-label=move || tr("nav.images")>
                            <Icon kind="image" />
                            <span>{move || tr("nav.images")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/music" attr:data-testid="nav-music" attr:aria-label=move || tr("nav.music")>
                            <Icon kind="audio" />
                            <span>{move || tr("nav.music")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/videos" attr:data-testid="nav-videos" attr:aria-label=move || tr("nav.videos")>
                            <Icon kind="video" />
                            <span>{move || tr("nav.videos")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/trash" attr:data-testid="nav-trash" attr:aria-label=move || tr("files.trash_title")>
                            <Icon kind="trash" />
                            <span>{move || tr("files.trash_title")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/notifications" attr:data-testid="nav-notifications" attr:aria-label=move || tr("notifications.title")>
                            <Icon kind="bell" />
                            <span>{move || tr("notifications.title")}</span>
                        </A>
                    </li>
                    <li>
                        <A href="/reports" attr:data-testid="nav-my-reports" attr:aria-label=move || tr("trust.my_reports")>
                            <Icon kind="flag" />
                            <span>{move || tr("trust.my_reports")}</span>
                        </A>
                    </li>
                    <Show when=move || is_admin.get() fallback=|| view! { <></> }>
                    <li>
                        <A href="/moderation" attr:data-testid="nav-moderation" attr:aria-label=move || tr("moderation.title")>
                            <Icon kind="shield" />
                            <span>{move || tr("moderation.title")}</span>
                        </A>
                    </li>
                    </Show>
                    <li>
                        <A href="/settings" attr:data-testid="nav-settings" attr:aria-label=move || tr("nav.settings")>
                            <Icon kind="gear" />
                            <span>{move || tr("nav.settings")}</span>
                        </A>
                    </li>
                </ul>
            </nav>
            </Show>

            <Show when=move || signed_in.get() fallback=|| view! { <></> }>
            <div class="sidebar-footer">
                <A href="/settings?tab=storage" attr:class="storage-card" on:click=move |_| mobile_nav_open.set(false)>
                    <div class="storage-card-header">
                        <Icon kind="storage" />
                        <span>{move || tr("settings.storage")}</span>
                    </div>
                    <div class="storage-card-meta">
                        {move || {
                            // FL-57: the meter is real used vs the real
                            // effective cap (`total_bytes` — the 100 GB
                            // default or the user's override). The bar
                            // is always shown now that a cap exists.
                            let usage = storage.get();
                            let used = usage.as_ref().map(|s| s.used_bytes).unwrap_or(0);
                            let total = usage.as_ref().map(|s| s.total_bytes).unwrap_or(0);
                            if total > 0 {
                                tr_params(
                                    "settings.quota_used",
                                    &[("used", &format_size(used)), ("total", &format_size(total))],
                                )
                            } else {
                                tr_params("storage.used_only", &[("used", &format_size(used))])
                            }
                        }}
                    </div>
                    <Show
                        when=move || storage.get().map(|s| s.total_bytes).unwrap_or(0) != 0
                        fallback=|| view! { <></> }
                    >
                        {move || {
                            let usage = storage.get();
                            let used = usage.as_ref().map(|s| s.used_bytes).unwrap_or(0);
                            let total = usage.as_ref().map(|s| s.total_bytes).unwrap_or(1).max(1);
                            let pct = ((used as f64 / total as f64) * PERCENT_SCALE).clamp(0.0, PERCENT_SCALE);
                            view! {
                                <div class="storage-bar-track" aria-hidden="true">
                                    <div class="storage-bar-fill" style=format!("width: {pct:.1}%")></div>
                                </div>
                            }
                        }}
                    </Show>
                </A>
            </div>
            </Show>
        </aside>
        }.into_any()}

        <Show when=move || mobile_nav_open.get() fallback=|| view! { <></> }>
            <div class="sidebar-backdrop" on:click=move |_| mobile_nav_open.set(false)></div>
        </Show>

        <header class="app-header" on:click=close_all>
            <nav class="nav" aria-label=move || tr("nav.label")>
                <button
                    type="button"
                    class="btn btn-icon mobile-menu-btn"
                    data-testid="mobile-menu-btn"
                    aria-label=move || tr("nav.menu")
                    aria-expanded=move || mobile_nav_open.get().to_string()
                    on:click=move |_| mobile_nav_open.set(true)
                >
                    <Icon kind="list" />
                </button>
                <SearchBox />
                <div class="header-spacer"></div>
                <div class="nav-end">
                    <button
                        type="button"
                        class="btn btn-icon header-circle-btn"
                        data-testid="header-help"
                        aria-label=move || tr("help.title")
                        title=move || tr("help.title")
                        on:click=move |ev| {
                            ev.stop_propagation();
                            menu_open.set(false);
                            notif_open.set(false);
                            launcher_open.set(false);
                            help_open.set(true);
                        }
                    >
                        <Icon kind="help" />
                    </button>

                    <Show when=move || signed_in.get() fallback=|| view! { <></> }>
                    <div class="notif-menu-wrap" on:click=move |ev: leptos::ev::MouseEvent| ev.stop_propagation()>
                        <button
                            type="button"
                            class="btn btn-icon header-circle-btn notif-trigger"
                            data-testid="notifications-toggle"
                            aria-label=move || tr("notifications.title")
                            title=move || tr("notifications.title")
                            aria-haspopup="true"
                            aria-expanded=move || notif_open.get().to_string()
                            on:click=toggle_notif
                        >
                            <Icon kind="bell" />
                            <Show when=move || { unread_count.get() > 0 } fallback=|| view! { <></> }>
                                <span class="notif-dot" aria-hidden="true"></span>
                            </Show>
                        </button>
                        <Show when=move || notif_open.get() fallback=|| view! { <></> }>
                            {move || view! {
                            <div
                                class="notif-popover"
                                role="dialog"
                                aria-label=move || tr("notifications.title")
                                data-testid="notifications-popover"
                            >
                                <div class="notif-popover-header">
                                    <strong>{move || tr("notifications.title")}</strong>
                                    <Show when=move || { unread_count.get() > 0 } fallback=|| view! { <></> }>
                                        <button type="button" class="btn-link" on:click=mark_all_read>
                                            {move || tr("notifications.mark_all_read")}
                                        </button>
                                    </Show>
                                </div>
                                <Show when=move || notif_loading.get() fallback=|| view! { <></> }>
                                    <p class="hint notif-empty">{move || tr("common.loading")}</p>
                                </Show>
                                <Show
                                    when=move || !notif_loading.get() && notifications.get().is_empty()
                                    fallback=|| view! { <></> }
                                >
                                    <p class="hint notif-empty">{move || tr("notifications.empty")}</p>
                                </Show>
                                <ul class="notif-list">
                                    <For each=move || notifications.get() key=|item| item.id.clone() let:item>
                                        {move || {
                                            let click_item = item.clone();
                                            let is_unread = !item.is_read;
                                            let text = notification_text(&item);
                                            let date = format_short_date_ms(item.created_at);
                                            view! {
                                                <li class="notif-item" class:unread=is_unread>
                                                    <button
                                                        type="button"
                                                        class="notif-item-btn"
                                                        on:click=move |_| open_notification.run(click_item.clone())
                                                    >
                                                        <span class="notif-item-text">{text}</span>
                                                        <span class="notif-item-date">{date}</span>
                                                    </button>
                                                </li>
                                            }
                                        }}
                                    </For>
                                </ul>
                                <div class="notif-popover-footer">
                                    <A href="/notifications" attr:class="btn btn-small" attr:data-testid="notifications-view-all">
                                        {move || tr("notifications.view_all")}
                                    </A>
                                </div>
                            </div>
                            }.into_any()}
                        </Show>
                    </div>
                    </Show>

                    // Review-fix round item 14: the header grid
                    // icon opens the apps launcher — the reference's
                    // 3×3 grid (Files, Images, Music, Videos,
                    // Activity, Favorites, Settings, Storage,
                    // Shared with me) + "Open in new tab" at the
                    // bottom. NO Recent tile (Recent lives in
                    // empty search now).
                    <Show when=move || signed_in.get() fallback=|| view! { <></> }>
                    <div class="launcher-menu-wrap" on:click=move |ev: leptos::ev::MouseEvent| ev.stop_propagation()>
                        <button
                            type="button"
                            class="btn btn-icon header-circle-btn"
                            data-testid="launcher-toggle"
                            aria-label=move || tr("launcher.title")
                            title=move || tr("launcher.title")
                            aria-haspopup="true"
                            aria-expanded=move || launcher_open.get().to_string()
                            on:click=move |ev| {
                                ev.stop_propagation();
                                menu_open.set(false);
                                notif_open.set(false);
                                launcher_open.update(|o| *o = !*o);
                            }
                        >
                            <Icon kind="grid" />
                        </button>
                        <Show when=move || launcher_open.get() fallback=|| view! { <></> }>
                            <div class="dropdown-menu launcher-menu" role="menu" data-testid="launcher-menu">
                                <div class="launcher-grid">
                                    <For each=move || LAUNCHER_ITEMS key=|(_, _, href)| *href let:item>
                                        {move || {
                                            let (label_key, icon_kind, href) = item;
                                            let destination = href.to_string();
                                            view! {
                                                <button
                                                    type="button"
                                                    role="menuitem"
                                                    class="launcher-item"
                                                    on:click=move |_| {
                                                        launcher_open.set(false);
                                                        navigate_to.run(destination.clone());
                                                    }
                                                >
                                                    <Icon kind=icon_kind />
                                                    <span>{move || tr(label_key)}</span>
                                                </button>
                                            }
                                        }}
                                    </For>
                                </div>
                                <button
                                    type="button"
                                    class="launcher-open-new-tab"
                                    data-testid="launcher-open-new-tab"
                                    on:click=move |_| {
                                        launcher_open.set(false);
                                        if let Some(window) = web_sys::window() {
                                            let href = window.location().href().unwrap_or_default();
                                            let _ = window.open_with_url_and_target(&href, "_blank");
                                        }
                                    }
                                >
                                    <Icon kind="external-link" />
                                    <span>{move || tr("launcher.open_in_new_tab")}</span>
                                </button>
                            </div>
                        </Show>
                    </div>
                    </Show>

                    <div class="settings-menu-wrap" on:click=move |ev: leptos::ev::MouseEvent| ev.stop_propagation()>
                        <Show
                            when=move || session.get().is_some()
                            fallback=|| view! {
                                <span class="anon-auth-links">
                                    <A href="/login" attr:class="btn" attr:data-testid="nav-login">{move || tr("nav.login")}</A>
                                    <A href="/register" attr:class="btn btn-primary" attr:data-testid="nav-register">{move || tr("auth.register.title")}</A>
                                </span>
                            }
                        >
                            <button
                                type="button"
                                class="account-pill"
                                data-testid="settings-menu-toggle"
                                aria-label=move || tr("nav.settings_menu")
                                aria-haspopup="true"
                                aria-expanded=move || menu_open.get().to_string()
                                on:click=toggle_menu
                            >
                                <UserAvatar
                                    avatar_url=session.get().and_then(|u| u.avatar_url)
                                    display_name=session.get().and_then(|u| u.display_name)
                                    email=session.get().map(|u| u.email).unwrap_or_default()
                                    size="small"
                                />
                                <span class="session-email" dir="ltr">
                                    {move || session.get().map(|u| u.email).unwrap_or_default()}
                                </span>
                                <Icon kind="chevron-down" />
                            </button>
                        </Show>

                        <Show when=move || menu_open.get() fallback=|| view! { <></> }>
                            {{
                                let navigate = navigate.clone();
                                move || view! {
                            <div
                                class="settings-menu account-menu"
                                role="menu"
                                data-testid="settings-menu"
                                on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                                    if ev.key() == "Escape" {
                                        menu_open.set(false);
                                    }
                                }
                            >
                                <div class="account-menu-identity">
                                    <UserAvatar
                                        avatar_url=session.get().and_then(|u| u.avatar_url)
                                        display_name=session.get().and_then(|u| u.display_name)
                                        email=session.get().map(|u| u.email).unwrap_or_default()
                                        size="large"
                                    />
                                    <div class="account-identity-text">
                                        <strong dir="ltr">
                                            {move || session.get().map(|u| u.email).unwrap_or_default()}
                                        </strong>
                                        <span>{move || tr("account.subtitle")}</span>
                                    </div>
                                </div>

                                <div class="settings-menu-section">
                                    <div class="settings-menu-heading-row">
                                        <Icon kind="language" />
                                        <span class="settings-menu-heading">{move || tr("settings.language")}</span>
                                    </div>
                                    <div class="locale-grid" role="group" aria-label=move || tr("settings.language")>
                                        <For
                                            each=move || available_locales().to_vec()
                                            key=|item| item.code()
                                            let:choice
                                        >
                                            <button
                                                type="button"
                                                class="locale-pill"
                                                class:locale-active=move || locale.get() == choice
                                                aria-pressed=move || (locale.get() == choice).to_string()
                                                data-testid=format!("settings-menu-language-{}", choice.code())
                                                on:click=move |_| {
                                                    set_locale(locale, choice);
                                                    persist_preferences(Some(choice), None);
                                                    menu_open.set(false);
                                                }
                                            >
                                                <Show when=move || locale.get() == choice fallback=|| view! { <></> }>
                                                    <Icon kind="check" />
                                                </Show>
                                                <span>{move || tr(&choice.label_key())}</span>
                                            </button>
                                        </For>
                                    </div>
                                </div>

                                <div class="settings-menu-section">
                                    <div class="settings-menu-heading-row">
                                        <Icon kind="sun" />
                                        <span class="settings-menu-heading">{move || tr("settings.theme")}</span>
                                    </div>
                                    <div class="appearance-cards" role="group" aria-label=move || tr("settings.theme")>
                                        <button
                                            type="button"
                                            class="appearance-card"
                                            class:active=move || theme.get() == Theme::Light
                                            aria-pressed=move || (theme.get() == Theme::Light).to_string()
                                            on:click=move |_| {
                                                set_theme(theme, Theme::Light);
                                                persist_preferences(None, Some(Theme::Light));
                                            }
                                        >
                                            <Show when=move || theme.get() == Theme::Light fallback=|| view! { <></> }>
                                                <span class="appearance-check" aria-hidden="true"><Icon kind="check" /></span>
                                            </Show>
                                            <Icon kind="sun" />
                                            <span>{move || tr("settings.theme_light")}</span>
                                        </button>
                                        <button
                                            type="button"
                                            class="appearance-card"
                                            class:active=move || theme.get() == Theme::Dark
                                            data-testid="settings-menu-theme"
                                            aria-pressed=move || (theme.get() == Theme::Dark).to_string()
                                            on:click=move |_| {
                                                set_theme(theme, Theme::Dark);
                                                persist_preferences(None, Some(Theme::Dark));
                                            }
                                        >
                                            <Show when=move || theme.get() == Theme::Dark fallback=|| view! { <></> }>
                                                <span class="appearance-check" aria-hidden="true"><Icon kind="check" /></span>
                                            </Show>
                                            <Icon kind="moon" />
                                            <span>{move || tr("settings.theme_dark")}</span>
                                        </button>
                                        <button
                                            type="button"
                                            class="appearance-card"
                                            class:active=move || theme.get() == Theme::System
                                            aria-pressed=move || (theme.get() == Theme::System).to_string()
                                            on:click=move |_| {
                                                set_theme(theme, Theme::System);
                                                persist_preferences(None, Some(Theme::System));
                                            }
                                        >
                                            <Show when=move || theme.get() == Theme::System fallback=|| view! { <></> }>
                                                <span class="appearance-check" aria-hidden="true"><Icon kind="check" /></span>
                                            </Show>
                                            <Icon kind="monitor" />
                                            <span>{move || tr("settings.theme_system")}</span>
                                        </button>
                                    </div>
                                </div>

                                <div class="settings-menu-section">
                                    // Review-fix round item 10: the
                                    // menu rows are Dashboard,
                                    // Settings (a plain menu row, not
                                    // a bordered box), and Storage
                                    // (usage text + yellow progress
                                    // bar + chevron, labeled
                                    // "Storage" — no Free Plan label).
                                    // Dashboard replaces the Activity
                                    // row (it is the new statistics
                                    // page); Settings opens via router
                                    // navigation, not an `<A>` href
                                    // (FL-40: the menu wrap stops
                                    // click propagation, so an `<A>`
                                    // inside it never reaches the
                                    // router).
                                    <button
                                        type="button"
                                        class="settings-menu-link"
                                        data-testid="account-menu-dashboard"
                                        on:click={
                                            let navigate = navigate.clone();
                                            move |_| {
                                                menu_open.set(false);
                                                navigate("/dashboard", Default::default());
                                            }
                                        }
                                    >
                                        <Icon kind="dashboard" />
                                        <span>{move || tr("dashboard.title")}</span>
                                    </button>
                                    <button
                                        type="button"
                                        class="settings-menu-link"
                                        data-testid="account-menu-settings"
                                        on:click={
                                            let navigate = navigate.clone();
                                            move |_| {
                                                menu_open.set(false);
                                                navigate("/settings", Default::default());
                                            }
                                        }
                                    >
                                        <Icon kind="gear" />
                                        <span>{move || tr("nav.settings")}</span>
                                    </button>
                                    <button
                                        type="button"
                                        class="settings-menu-link account-menu-storage"
                                        data-testid="account-menu-storage"
                                        on:click={
                                            let navigate = navigate.clone();
                                            move |_| {
                                                menu_open.set(false);
                                                navigate("/settings?tab=storage", Default::default());
                                            }
                                        }
                                    >
                                        <Icon kind="storage" />
                                        <span class="account-menu-storage-text">
                                            <span>{move || tr("settings.storage")}</span>
                                            <span class="hint">
                                                {move || {
                                                    let usage = storage.get();
                                                    let used = usage.as_ref().map(|s| s.used_bytes).unwrap_or(0);
                                                    let total = usage.as_ref().map(|s| s.total_bytes).unwrap_or(0);
                                                    if total > 0 {
                                                        tr_params(
                                                            "settings.quota_used",
                                                            &[("used", &format_size(used)), ("total", &format_size(total))],
                                                        )
                                                    } else {
                                                        tr_params("storage.used_only", &[("used", &format_size(used))])
                                                    }
                                                }}
                                            </span>
                                            <Show
                                                when=move || storage.get().map(|s| s.total_bytes).unwrap_or(0) != 0
                                                fallback=|| view! { <></> }
                                            >
                                                {move || {
                                                    let usage = storage.get();
                                                    let used = usage.as_ref().map(|s| s.used_bytes).unwrap_or(0);
                                                    let total = usage.as_ref().map(|s| s.total_bytes).unwrap_or(1).max(1);
                                                    let pct = ((used as f64 / total as f64) * PERCENT_SCALE).clamp(0.0, PERCENT_SCALE);
                                                    view! {
                                                        <span class="storage-bar-track" aria-hidden="true">
                                                            <span class="storage-bar-fill" style=format!("width: {pct:.1}%")></span>
                                                        </span>
                                                    }
                                                }}
                                            </Show>
                                        </span>
                                        <Icon kind="chevron-right" />
                                    </button>
                                </div>

                                <Show when=move || session.get().is_some() fallback=|| view! { <></> }>
                                    <div class="settings-menu-section">
                                        <button
                                            type="button"
                                            class="btn btn-signout"
                                            data-testid="settings-menu-logout"
                                            on:click=do_logout
                                        >
                                            <Icon kind="logout" />
                                            <span>{move || tr("nav.logout")}</span>
                                        </button>
                                    </div>
                                </Show>
                            </div>
                            }.into_any() }}
                        </Show>
                    </div>
                </div>
            </nav>
        </header>

        <nav
            class="mobile-bottom-nav"
            data-testid="mobile-bottom-nav"
            aria-label=move || tr("nav.primary_label")
        >
            <A href="/home" attr:data-testid="bottom-nav-home">
                <Icon kind="home" />
                <span>{move || tr("nav.home")}</span>
            </A>
            <A href="/search" attr:data-testid="bottom-nav-discover">
                <Icon kind="compass" />
                <span>{move || tr("nav.discover")}</span>
            </A>
            <A href="/libraries" attr:data-testid="bottom-nav-libraries">
                <Icon kind="library" />
                <span>{move || tr("nav.libraries")}</span>
            </A>
            <Show
                when=move || signed_in.get()
                fallback=|| view! {
                    <A href="/login" attr:data-testid="bottom-nav-login">
                        <Icon kind="user" />
                        <span>{move || tr("nav.login")}</span>
                    </A>
                }
            >
            <A href="/files" attr:data-testid="bottom-nav-my-files">
                <Icon kind="folder" />
                <span>{move || tr("nav.my_files")}</span>
            </A>
            </Show>
            <button
                type="button"
                data-testid="bottom-nav-more"
                aria-label=move || tr("nav.more")
                aria-expanded=move || mobile_nav_open.get().to_string()
                on:click=move |_| mobile_nav_open.set(true)
            >
                <Icon kind="list" />
                <span>{move || tr("nav.more")}</span>
            </button>
        </nav>

        <Show when=move || help_open.get() fallback=|| view! { <></> }>
            {move || view! {
            <div class="dialog-overlay" on:click=move |_| help_open.set(false)>
                <div
                    class="dialog help-dialog"
                    role="dialog"
                    aria-modal="true"
                    aria-label=move || tr("help.title")
                    on:click=move |ev| ev.stop_propagation()
                    on:keydown=move |ev: leptos::ev::KeyboardEvent| {
                        if ev.key() == "Escape" {
                            help_open.set(false);
                        }
                    }
                >
                    <div class="dialog-header-row">
                        <h2>{move || tr("help.title")}</h2>
                        <button type="button" class="btn btn-icon" id="help-dialog-close" aria-label=move || tr("common.close") on:click=move |_| help_open.set(false)>
                            <Icon kind="close" />
                        </button>
                    </div>
                    <dl class="shortcuts-list">
                        <div>
                            <dt><kbd>{move || tr("search.shortcut_ctrl_k")}</kbd></dt>
                            <dd>{move || tr("help.shortcut_search")}</dd>
                        </div>
                        <div>
                            <dt><kbd>"← / →"</kbd></dt>
                            <dd>{move || tr("help.shortcut_lightbox")}</dd>
                        </div>
                        <div>
                            <dt><kbd>"Esc"</kbd></dt>
                            <dd>{move || tr("help.shortcut_escape")}</dd>
                        </div>
                    </dl>
                    <p class="hint">{move || tr("files.upload_hint")}</p>
                </div>
            </div>
            }.into_any()}
        </Show>
        </>
    }
    .into_any()
}
