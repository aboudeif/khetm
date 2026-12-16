//! Profile pages (`/users/:id`, `/users/:id/followers`,
//! `/me/following`) — Phase UI-3 profiles (plan §3.5, §5.6).
//!
//! Rich profile header from the full profile DTO (the one DTO
//! that carries `avatar_url`): avatar with initials fallback,
//! display name, bio, website, follower/following/library counts,
//! member-since date, follow/unfollow, block/unblock and report
//! controls, and — for the owner — bio/website editing through
//! `PATCH /me/profile`. Profile information is visually separated
//! from the personal activity wall below it.
//!
//! Backend gaps (documented in docs/implementation/
//! ui-3-libraries.md, not worked around): there is no endpoint
//! for another user's following list or owned-libraries list
//! (only counts), and the profile DTO carries no block state, so
//! block state is read from `GET /me/blocks`. Authorization is
//! the server's; a blocked/suspended profile answers 404 and
//! renders that localized error.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, FollowTargetItem, PublicProfileItem, block_user, get_public_profile,
    list_followers_page, list_my_blocks, list_my_following_page, unblock_user, update_my_profile,
    use_session,
};
use crate::components::icons::Icon;
use crate::components::social::{ActorAvatar, FollowButton, PersonIdentity, ReportButton};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_now, tr_params};
use crate::pages::feed::WallList;

/// Shared error banner (localized, never raw server text).
#[component]
fn ErrorBanner(error: RwSignal<Option<ApiError>>) -> impl IntoView {
    view! {
        <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
            <p class="error" role="alert">
                {move || error.get().map(|err| err.message()).unwrap_or_default()}
            </p>
        </Show>
    }
}

#[component]
pub fn ProfilePage() -> impl IntoView {
    let params = use_params_map();
    let user_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let profile: RwSignal<Option<PublicProfileItem>> = RwSignal::new(None);
    let blocked: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(true);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    // Page-level so the saved notice survives the profile reload
    // that follows a successful edit.
    let notice: RwSignal<Option<String>> = RwSignal::new(None);

    // Only the latest load may write: a slow initial fetch must
    // never overwrite a post-mutation refresh.
    let load_generation = Arc::new(AtomicU64::new(0));
    let load: Callback<String> = Callback::new(move |id: String| {
        loading.set(true);
        let generation = load_generation.clone();
        let mine = generation.fetch_add(1, Ordering::SeqCst) + 1;
        let is_current = move || generation.load(Ordering::SeqCst) == mine;
        spawn_local(async move {
            match get_public_profile(&id).await {
                Ok(item) => {
                    if is_current() {
                        error.set(None);
                        profile.set(Some(item));
                    }
                }
                Err(err) => {
                    if is_current() {
                        error.set(Some(err));
                    }
                }
            }
            // The profile DTO has no block state; /me/blocks is
            // the real source. A failure here must not hide the
            // profile, but it is still surfaced, never silent.
            match list_my_blocks().await {
                Ok(items) => {
                    if is_current() {
                        blocked.set(items.iter().any(|item| item.user_id == id));
                    }
                }
                Err(err) => {
                    if is_current() {
                        error.set(Some(err));
                    }
                }
            }
            if is_current() {
                loading.set(false);
            }
        });
    });
    Effect::new(move |_| {
        if let Some(id) = user_id.get() {
            load.run(id);
        }
    });
    // Header mounts once per user id: recreating it on every
    // refresh disposed the edit/report/block controls
    // mid-interaction. Live fields read the profile signal.
    let mounted: RwSignal<Option<PublicProfileItem>> = RwSignal::new(None);
    Effect::new(move |_| {
        if let Some(item) = profile.get() {
            let already = mounted
                .get_untracked()
                .is_some_and(|current| current.id == item.id);
            if !already {
                mounted.set(Some(item));
            }
        }
    });

    view! {
        <section class="profile-page" data-testid="profile-page">
            <ErrorBanner error=error />
            <Show when=move || notice.get().is_some() fallback=|| view! { <></> }>
                <p class="success" role="status" data-testid="profile-edit-saved">
                    {move || notice.get().unwrap_or_default()}
                </p>
            </Show>
            <Show
                when=move || loading.get() && profile.get().is_none()
                fallback=|| view! { <></> }
            >
                <p class="hint" role="status" data-testid="profile-loading">
                    {move || tr("common.loading")}
                </p>
            </Show>
            {move || {
                mounted.get().map(|item| {
                    view! {
                        <ProfileHeader
                            profile=item
                            profile_signal=profile
                            blocked=blocked
                            error=error
                            notice=notice
                            reload=load
                        />
                    }
                })
            }}
            {move || {
                user_id.get().map(|id| {
                    view! {
                        <section
                            class="profile-wall-section"
                            data-testid="profile-wall"
                        >
                            <h2>{move || tr("post.wall")}</h2>
                            <WallList path=format!("users/{id}/wall") />
                        </section>
                    }
                })
            }}
        </section>
    }
}

/// Rich profile header: identity, bio/website, counts, and the
/// follow/block/report (or edit, for self) controls.
#[component]
fn ProfileHeader(
    profile: PublicProfileItem,
    profile_signal: RwSignal<Option<PublicProfileItem>>,
    blocked: RwSignal<bool>,
    error: RwSignal<Option<ApiError>>,
    notice: RwSignal<Option<String>>,
    #[prop(into)] reload: Callback<String>,
) -> impl IntoView {
    let is_self = profile.is_self;
    let follow_profile_id = profile.id.clone();
    let reload_profile_id = profile.id.clone();
    let edit_profile = profile.clone();
    view! {
        <header class="profile-card" data-testid="profile-header">
            {move || {
                profile_signal.get().map(|item| {
                    view! { <ProfileIdentity profile=item /> }
                })
            }}
            {if is_self {
                view! {
                    <ProfileEditForm
                        profile=edit_profile
                        error=error
                        notice=notice
                        reload=reload
                    />
                    <p class="row-actions">
                        <a class="btn btn-small" href="/me/following">
                            {move || tr("social.following")}
                        </a>
                    </p>
                }
                    .into_any()
            } else {
                view! {
                    <div class="row-actions">
                        <FollowButton
                            target_kind="user"
                            target_id=follow_profile_id
                            initial_following=profile.is_following
                            test_id="profile-follow-toggle"
                            primary=true
                            on_changed=Callback::new(move |_| {
                                reload.run(reload_profile_id.clone())
                            })
                        />
                        <BlockButton
                            user_id=profile.id.clone()
                            blocked=blocked
                            error=error
                        />
                        <ReportButton
                            target_kind="user".to_string()
                            target_id=profile.id.clone()
                        />
                    </div>
                }
                    .into_any()
            }}
        </header>
    }
}

/// Identity block (avatar, name, bio, website, counts),
/// re-rendered from the latest profile DTO on refresh.
#[component]
fn ProfileIdentity(profile: PublicProfileItem) -> impl IntoView {
    let followers = profile.follower_count.to_string();
    let following = profile.following_count.to_string();
    let libraries = profile.library_count.to_string();
    let followers_href = format!("/users/{}/followers", profile.id);
    let website = profile.website.clone();
    let has_website = !website.is_empty();
    let bio = profile.bio.clone();
    let created_at = profile.created_at;
    view! {
            <div class="profile-header-main">
                <ActorAvatar
                    name=profile.display_name.clone()
                    avatar_url=profile.avatar_url.clone()
                    large=true
                />
                <div>
                    <h1 dir="auto">{profile.display_name.clone()}</h1>
                    {(!bio.is_empty()).then(|| {
                        view! {
                            <p class="profile-bio" dir="auto">
                                {bio}
                            </p>
                        }
                    })}
                    <Show when=move || has_website fallback=|| view! { <></> }>
                        <p>
                            <a
                                href=website.clone()
                                target="_blank"
                                rel="noopener noreferrer"
                                data-testid="profile-website"
                            >
                                {website.clone()}
                            </a>
                        </p>
                    </Show>
                    <p class="library-meta" data-testid="profile-counts">
                        <a href=followers_href data-testid="profile-followers-link">
                            {move || {
                                tr_params(
                                    "social.followers_count",
                                    &[("count", followers.as_str())],
                                )
                            }}
                        </a>
                        {" · "}
                        {move || {
                            tr_params(
                                "social.following_count",
                                &[("count", following.as_str())],
                            )
                        }}
                        {" · "}
                        {move || {
                            tr_params(
                                "social.libraries_count",
                                &[("count", libraries.as_str())],
                            )
                        }}
                        {(created_at > 0).then(|| {
                            view! {
                                {" · "}
                                <time title=format_datetime_ms(created_at)>
                                    {move || {
                                        tr_params(
                                            "profile.member_since",
                                            &[(
                                                "date",
                                                format_relative_now_ms(created_at)
                                                    .as_str(),
                                            )],
                                        )
                                    }}
                                </time>
                            }
                        })}
                    </p>
                </div>
            </div>
    }
}

/// Block/unblock toggle. Blocking hides both profiles from each
/// other (server rule); the state shown comes from `/me/blocks`
/// and is only changed after a confirmed request.
#[component]
fn BlockButton(
    user_id: String,
    blocked: RwSignal<bool>,
    error: RwSignal<Option<ApiError>>,
) -> impl IntoView {
    let pending: RwSignal<bool> = RwSignal::new(false);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let session = use_session();
    let resolved = crate::api::use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let user_id = StoredValue::new(user_id);
    view! {
        <Show when=move || anonymous.get() fallback=move || view! {
        <span class="follow-button-wrap">
            <button
                type="button"
                class="btn btn-small"
                data-testid="profile-block-toggle"
                aria-pressed=move || blocked.get().to_string()
                disabled=move || pending.get()
                on:click=move |_| {
                    if pending.get() {
                        return;
                    }
                    pending.set(true);
                    error.set(None);
                    notice.set(None);
                    let was_blocked = blocked.get();
                    let user_id = user_id.get_value();
                    spawn_local(async move {
                        let result = if was_blocked {
                            unblock_user(&user_id).await
                        } else {
                            block_user(&user_id).await
                        };
                        match result {
                            Ok(()) => {
                                blocked.set(!was_blocked);
                                notice.set(Some(tr_now(if was_blocked {
                                    "trust.unblocked"
                                } else {
                                    "trust.blocked"
                                })));
                            }
                            Err(err) => error.set(Some(err)),
                        }
                        pending.set(false);
                    });
                }
            >
                {move || {
                    tr(if blocked.get() {
                        "trust.unblock"
                    } else {
                        "trust.block"
                    })
                }}
            </button>
            <Show when=move || notice.get().is_some() fallback=|| view! { <></> }>
                <span class="success" role="status">
                    {move || notice.get().unwrap_or_default()}
                </span>
            </Show>
        </span>
        }>
            <a class="btn btn-small" href="/login" data-testid="profile-block-sign-in">
                {move || tr("trust.block")}
            </a>
        </Show>
    }
}

/// Edit own bio/website (`PATCH /me/profile`, server-validated).
#[component]
fn ProfileEditForm(
    profile: PublicProfileItem,
    error: RwSignal<Option<ApiError>>,
    notice: RwSignal<Option<String>>,
    #[prop(into)] reload: Callback<String>,
) -> impl IntoView {
    let open: RwSignal<bool> = RwSignal::new(false);
    let bio: RwSignal<String> = RwSignal::new(profile.bio.clone());
    let website: RwSignal<String> = RwSignal::new(profile.website.clone());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let profile_id = StoredValue::new(profile.id.clone());
    view! {
        <div class="profile-edit" data-testid="profile-edit">
            <button
                type="button"
                class="btn btn-small"
                data-testid="profile-edit-toggle"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|value| *value = !*value)
            >
                {move || tr("profile.edit")}
            </button>
            <Show when=move || open.get() fallback=|| view! { <></> }>
                <form
                    class="profile-edit-form"
                    aria-label=move || tr("profile.edit")
                    on:submit=move |ev| {
                        ev.prevent_default();
                        if pending.get() {
                            return;
                        }
                        pending.set(true);
                        error.set(None);
                        notice.set(None);
                        let bio_value = bio.get().trim().to_string();
                        let website_value = website.get().trim().to_string();
                        let profile_id = profile_id.get_value();
                        spawn_local(async move {
                            match update_my_profile(&bio_value, &website_value).await {
                                Ok(_) => {
                                    notice.set(Some(tr_now("profile.saved")));
                                    open.set(false);
                                    reload.run(profile_id);
                                }
                                Err(err) => error.set(Some(err)),
                            }
                            pending.set(false);
                        });
                    }
                >
                    <label>
                        {move || tr("profile.bio")}
                        <textarea
                            rows="3"
                            maxlength="500"
                            dir="auto"
                            data-testid="profile-edit-bio"
                            placeholder=move || tr("profile.bio_placeholder")
                            prop:value=move || bio.get()
                            on:input=move |ev| bio.set(event_target_value(&ev))
                        ></textarea>
                    </label>
                    <label>
                        {move || tr("profile.website")}
                        <input
                            type="url"
                            maxlength="200"
                            data-testid="profile-edit-website"
                            placeholder=move || tr("profile.website_placeholder")
                            prop:value=move || website.get()
                            on:input=move |ev| website.set(event_target_value(&ev))
                        />
                    </label>
                    <div class="row-actions">
                        <button
                            type="submit"
                            class="btn btn-primary btn-small"
                            data-testid="profile-edit-save"
                            disabled=move || pending.get()
                        >
                            {move || tr("common.save")}
                        </button>
                        <button
                            type="button"
                            class="btn btn-small"
                            disabled=move || pending.get()
                            on:click=move |_| open.set(false)
                        >
                            {move || tr("common.cancel")}
                        </button>
                    </div>
                </form>
            </Show>
        </div>
    }
}

/// Followers of one user (`/users/:id/followers`), cursor-paginated.
#[component]
pub fn FollowersPage() -> impl IntoView {
    let params = use_params_map();
    let user_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let followers: RwSignal<Vec<FollowTargetItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(true);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let generation: RwSignal<u64> = RwSignal::new(0);
    let load: Callback<bool> = Callback::new(move |append: bool| {
        let Some(id) = user_id.get_untracked() else {
            return;
        };
        if append && (loading.get() || next_token.get().is_none()) {
            return;
        }
        generation.update(|v| *v += 1);
        let mine = generation.get();
        let token = if append { next_token.get() } else { None };
        loading.set(true);
        spawn_local(async move {
            match list_followers_page(&id, token.as_deref()).await {
                Ok(page) => {
                    if generation.get() != mine {
                        return;
                    }
                    error.set(None);
                    has_more.set(page.next_page_token.is_some());
                    next_token.set(page.next_page_token);
                    if append {
                        followers.update(|cur| {
                            for item in page.items {
                                if !cur.iter().any(|seen| seen.target_id == item.target_id) {
                                    cur.push(item);
                                }
                            }
                        });
                    } else {
                        followers.set(page.items);
                    }
                    has_items.set(!followers.get().is_empty());
                }
                Err(err) => {
                    if generation.get() == mine {
                        error.set(Some(err));
                    }
                }
            }
            if generation.get() == mine {
                loading.set(false);
            }
        });
    });
    Effect::new(move |_| {
        if user_id.get().is_some() {
            load.run(false);
        }
    });
    view! {
        <section class="profile-page" data-testid="followers-page">
            <h1>{move || tr("social.followers")}</h1>
            <ErrorBanner error=error />
            <Show when=move || loading.get() && followers.get().is_empty() fallback=|| view! { <></> }>
                <crate::components::states::LoadingState />
            </Show>
            <Show
                when=move || !loading.get() && followers.get().is_empty() && error.get().is_none()
                fallback=|| view! { <></> }
            >
                <crate::components::states::EmptyState message_key="social.followers_empty" />
            </Show>
            <div class="feed-list">
                {move || {
                    followers.get().into_iter().map(|follower| {
                        view! {
                            <article class="feed-card" data-testid="follower-row">
                                {match follower.avatar_url.clone() {
                                    Some(url) => view! {
                                        <PersonIdentity user_id=follower.target_id.clone() name=follower.name.clone() avatar_url=url />
                                    }.into_any(),
                                    None => view! {
                                        <PersonIdentity user_id=follower.target_id.clone() name=follower.name.clone() />
                                    }.into_any(),
                                }}
                            </article>
                        }
                    }).collect_view()
                }}
            </div>
            <crate::components::states::LoadMore
                has_more=has_more loading=loading has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="followers-load-more"
            />
        </section>
    }
}

/// Who/what the caller follows (`/me/following`), filterable by
/// kind through the backend `kind` parameter. There is no
/// endpoint for another user's following list (documented gap).
#[component]
pub fn FollowingPage() -> impl IntoView {
    // "all" | "user" | "library" | "file"
    let filter: RwSignal<String> = RwSignal::new("all".to_string());
    let following: RwSignal<Vec<FollowTargetItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(true);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let generation: RwSignal<u64> = RwSignal::new(0);
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if append && (loading.get() || next_token.get().is_none()) {
            return;
        }
        generation.update(|v| *v += 1);
        let mine = generation.get();
        let kind = filter.get_untracked();
        let token = if append { next_token.get() } else { None };
        loading.set(true);
        spawn_local(async move {
            let kind_filter = (kind != "all").then_some(kind.as_str());
            match list_my_following_page(kind_filter, token.as_deref()).await {
                Ok(page) => {
                    if generation.get() != mine {
                        return;
                    }
                    error.set(None);
                    has_more.set(page.next_page_token.is_some());
                    next_token.set(page.next_page_token);
                    if append {
                        following.update(|cur| {
                            for item in page.items {
                                if !cur.iter().any(|seen| {
                                    seen.target_kind == item.target_kind
                                        && seen.target_id == item.target_id
                                }) {
                                    cur.push(item);
                                }
                            }
                        });
                    } else {
                        following.set(page.items);
                    }
                    has_items.set(!following.get().is_empty());
                }
                Err(err) => {
                    if generation.get() == mine {
                        error.set(Some(err));
                    }
                }
            }
            if generation.get() == mine {
                loading.set(false);
            }
        });
    });
    Effect::new(move |_| {
        let _ = filter.get();
        load.run(false);
    });
    view! {
        <section class="profile-page" data-testid="following-page">
            <h1>{move || tr("social.following")}</h1>
            <div
                class="library-filter-pills"
                role="group"
                aria-label=move || tr("social.following")
            >
                {["all", "user", "library", "file"]
                    .into_iter()
                    .map(|kind| {
                        let label_key = match kind {
                            "user" => "search.type.people",
                            "library" => "search.type.libraries",
                            "file" => "search.type.files",
                            _ => "search.type.all",
                        };
                        view! {
                            <button
                                type="button"
                                class="btn btn-small"
                                class:btn-primary=move || filter.get() == kind
                                data-testid=format!("following-filter-{kind}")
                                aria-pressed=move || (filter.get() == kind).to_string()
                                on:click=move |_| filter.set(kind.to_string())
                            >
                                {move || tr(label_key)}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <ErrorBanner error=error />
            <Show when=move || loading.get() fallback=|| view! { <></> }>
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show
                when=move || !loading.get() && following.get().is_empty()
                fallback=|| view! { <></> }
            >
                <div class="empty-state-card">
                    <Icon kind="library" />
                    <p>{move || tr("social.following_empty")}</p>
                </div>
            </Show>
            <div class="feed-list">
                {move || {
                    following
                        .get()
                        .into_iter()
                        .map(|target| {
                            view! {
                                <FollowingRow target=target />
                            }
                        })
                        .collect_view()
                }}
            </div>
            <crate::components::states::LoadMore
                has_more=has_more loading=loading has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="following-load-more"
            />
        </section>
    }
}

/// One followed target with its kind chip and destination.
#[component]
fn FollowingRow(target: FollowTargetItem) -> impl IntoView {
    let kind_key = format!("search.type.{}", target.target_kind);
    view! {
        <article class="feed-card" data-testid="following-row">
            <span class="feed-kind-chip">{move || tr(&kind_key)}</span>
            {" "}
            {match target.target_kind.as_str() {
                "user" => match target.avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity user_id=target.target_id.clone() name=target.name.clone() avatar_url=url />
                    }.into_any(),
                    None => view! {
                        <PersonIdentity user_id=target.target_id.clone() name=target.name.clone() />
                    }.into_any(),
                }
                "library" => view! {
                    <a href=format!("/libraries/{}", target.target_id) dir="auto">
                        {target.name.clone()}
                    </a>
                }
                    .into_any(),
                "file" => view! {
                    <a href=format!("/files?select={}", target.target_id) dir="auto">
                        {target.name.clone()}
                    </a>
                }
                    .into_any(),
                _ => view! { <span dir="auto">{target.name.clone()}</span> }.into_any(),
            }}
        </article>
    }
}
