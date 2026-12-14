//! Home feed (`/home`), post details (`/posts/:id`), and unified
//! search (`/search`) — Stage 3 surfaces refined in Phase UI-2:
//! Discover/Following toggle, category tabs, content-primary feed
//! cards with actor identity and localized relative timestamps,
//! reaction/comment controls, a searchable attachment composer,
//! and a recommendations rail whose follow actions surface their
//! real state.
//!
//! Post details choice (documented): comments expand inline on
//! the card for quick discussion, and `/posts/:id` is the
//! canonical, linkable post page rendering the same dedicated
//! `PostComments` component. Both use the real post endpoints.
//!
//! Authorization is the server's; these pages only render what
//! the API returns (visibility is re-evaluated server-side on
//! every read), and every mutation shows pending/error state and
//! adopts the server's response.

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, DiscoveryResponse, FeedItem, FileItem, PostDetailItem, UnifiedHitItem, create_post,
    fetch_discovery, fetch_feed, fetch_wall, follow_target, get_post, list_files_all,
    unfollow_target, unified_search,
};
use crate::components::icons::Icon;
use crate::components::social::{
    ActorAvatar, AttachmentPreview, NodePreview, PostComments, ReactionControl, ReportButton,
    comment_count_label, file_icon_kind, file_type_badge,
};
use crate::format::{format_datetime_ms, format_relative_now_ms, format_size};
use crate::i18n::{tr, tr_params};

const CATEGORIES: [&str; 7] = [
    "all",
    "posts",
    "files",
    "live",
    "debates",
    "libraries",
    "contributions",
];

fn category_label(category: &str) -> String {
    tr(&format!("feed.category.{category}"))
}

/// Activity description without the actor's name — the card header
/// already names (and links) the actor, so embedding `{actor}`
/// here duplicated it. Library templates likewise leave the
/// library name to the card's library block, the primary target.
fn activity_line(item: &FeedItem) -> String {
    match item.activity_type.as_str() {
        "post_created" => tr("feed.activity.post_created"),
        "library_created" => tr("feed.activity.library_created"),
        "library_joined" => tr("feed.activity.library_joined"),
        "library_content_added" => tr("feed.activity.library_content_added"),
        "file_shared" => tr("feed.activity.file_shared"),
        "live_started" => tr("feed.activity.live_started"),
        "debate_started" => tr("feed.activity.debate_started"),
        "contribution_created" => tr("feed.activity.contribution_created"),
        "follow_created" => {
            let target = item
                .target_user
                .as_ref()
                .map(|user| user.name.clone())
                .or_else(|| item.library.as_ref().map(|library| library.name.clone()))
                .or_else(|| item.node.as_ref().map(|node| node.name.clone()))
                .unwrap_or_default();
            tr_params(
                "feed.activity.follow_created",
                &[("target", target.as_str())],
            )
        }
        _ => String::new(),
    }
}

/// Keyed-list identity for a feed card, including the mutable
/// post counts so a refreshed page re-renders changed cards
/// instead of reusing stale keyed views.
fn feed_item_key(item: &FeedItem) -> String {
    match &item.post {
        Some(post) => format!(
            "{}:{}:{}:{}",
            item.id,
            post.reaction_count,
            post.comment_count,
            post.my_reaction.as_deref().unwrap_or_default()
        ),
        None => item.id.clone(),
    }
}

/// Reportable target for a card, when it has one.
fn report_target_of(item: &FeedItem) -> Option<(&'static str, String)> {
    if let Some(post) = &item.post {
        Some(("post", post.id.clone()))
    } else if let Some(live) = &item.live {
        Some(("live_session", live.id.clone()))
    } else if let Some(debate) = &item.debate {
        Some(("debate", debate.id.clone()))
    } else if let Some(contribution) = &item.contribution {
        Some(("contribution", contribution.id.clone()))
    } else if let Some(node) = &item.node {
        Some((
            if node.kind == "folder" {
                "folder"
            } else {
                "file"
            },
            node.id.clone(),
        ))
    } else {
        item.library
            .as_ref()
            .map(|library| ("library", library.id.clone()))
    }
}

/// One feed activity card (plan §5.2): actor header (initials
/// avatar — social DTOs carry no `avatar_url` — name link,
/// activity description, localized relative timestamp), then the
/// content itself as the primary object, then real actions.
#[component]
pub fn FeedCard(item: FeedItem) -> impl IntoView {
    let line = activity_line(&item);
    let actor_href = format!("/users/{}", item.actor.id);
    let created_at = item.created_at;
    let report = report_target_of(&item);
    let post = item.post.clone();
    let node = item.node.clone();
    let library = item.library.clone();
    let live = item.live.clone();
    let debate = item.debate.clone();
    let contribution = item.contribution.clone();
    let target_user = item.target_user.clone();
    let has_post = post.is_some();

    view! {
        <article class="feed-card" data-testid="feed-card">
            <header class="feed-card-header">
                <ActorAvatar name=item.actor.name.clone() />
                <div>
                    <a href=actor_href dir="auto">
                        {item.actor.name.clone()}
                    </a>
                    <p class="feed-meta">
                        {(!line.is_empty()).then(|| view! { <span>{line}</span> {" · "} })}
                        <time title=format_datetime_ms(created_at)>
                            {format_relative_now_ms(created_at)}
                        </time>
                    </p>
                </div>
            </header>

            {post.map(|post| {
                let attachments = post.attachments.clone();
                let comment_count: RwSignal<i64> = RwSignal::new(post.comment_count);
                let comments_open: RwSignal<bool> = RwSignal::new(false);
                let menu_open: RwSignal<bool> = RwSignal::new(false);
                let post_href = format!("/posts/{}", post.id);
                let post_id = StoredValue::new(post.id.clone());
                view! {
                    <div class="feed-post">
                        <p class="feed-post-body" dir="auto">
                            {post.body.clone()}
                        </p>
                        <For
                            each=move || attachments.clone()
                            key=|attachment| attachment.file_id.clone()
                            let:attachment
                        >
                            <AttachmentPreview attachment=attachment />
                        </For>
                        <div class="feed-card-actions">
                            <ReactionControl
                                target_kind="post"
                                target_id=post.id.clone()
                                initial_count=post.reaction_count
                                initial_my_reaction=post.my_reaction.clone()
                            />
                            <button
                                type="button"
                                class="btn btn-small"
                                data-testid="post-comments-toggle"
                                aria-expanded=move || comments_open.get().to_string()
                                on:click=move |_| {
                                    comments_open.update(|open| *open = !*open)
                                }
                            >
                                {move || comment_count_label(comment_count.get())}
                            </button>
                            <span class="post-more-wrap">
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    data-testid="post-more-actions"
                                    aria-haspopup="true"
                                    aria-expanded=move || menu_open.get().to_string()
                                    on:click=move |_| {
                                        menu_open.update(|open| *open = !*open)
                                    }
                                >
                                    {move || tr("post.more_actions")}
                                </button>
                                <Show when=move || menu_open.get() fallback=|| view! { <></> }>
                                    <span class="post-more-menu">
                                        <a class="btn btn-small" href=post_href.clone()>
                                            {move || tr("post.open")}
                                        </a>
                                        <ReportButton
                                            target_kind="post".to_string()
                                            target_id=post_id.get_value()
                                        />
                                    </span>
                                </Show>
                            </span>
                        </div>
                        <Show when=move || comments_open.get() fallback=|| view! { <></> }>
                            <PostComments
                                post_id=post_id.get_value()
                                on_count_changed=Callback::new(move |count: i64| {
                                    comment_count.set(count)
                                })
                            />
                        </Show>
                    </div>
                }
            })}

            {node.map(|node| view! { <NodePreview node=node /> })}

            {library.map(|library| {
                let href = format!("/libraries/{}", library.id);
                let members = library.member_count.to_string();
                let visibility_key = if library.visibility == "members" {
                    "feed.library_visibility_members"
                } else {
                    "feed.library_visibility_public"
                };
                view! {
                    <div class="feed-library">
                        <p class="feed-card-title">
                            <Icon kind="library" />
                            <a href=href dir="auto">
                                {library.name.clone()}
                            </a>
                        </p>
                        <p class="feed-meta">
                            {move || tr(visibility_key)}
                            {" · "}
                            {
                                let members = members.clone();
                                move || {
                                    tr_params(
                                        "libraries.members_count",
                                        &[("count", members.as_str())],
                                    )
                                }
                            }
                        </p>
                    </div>
                }
            })}

            {live.map(|live| {
                let viewers = live.viewer_count.to_string();
                let host_href = format!("/users/{}", live.host_id);
                let host_name = live.host_name.clone();
                let status_key = format!("live.status.{}", live.status);
                view! {
                    <div class="feed-live">
                        <p class="feed-card-title">
                            <span class="live-badge">
                                {move || tr(&status_key)}
                            </span>
                            <strong dir="auto">{live.title.clone()}</strong>
                        </p>
                        {(!live.description.is_empty()).then(|| {
                            view! {
                                <p class="feed-post-body" dir="auto">
                                    {live.description.clone()}
                                </p>
                            }
                        })}
                        <p class="feed-meta">
                            <a href=host_href dir="auto">
                                {
                                    let host_name = host_name.clone();
                                    move || {
                                        tr_params(
                                            "feed.hosted_by",
                                            &[("name", host_name.as_str())],
                                        )
                                    }
                                }
                            </a>
                            {" · "}
                            {
                                let viewers = viewers.clone();
                                move || {
                                    tr_params(
                                        "feed.viewers_count",
                                        &[("count", viewers.as_str())],
                                    )
                                }
                            }
                            {live.join_url.clone().map(|url| {
                                view! {
                                    {" · "}
                                    <a href=url target="_blank" rel="noopener noreferrer">
                                        {move || tr("live.external_join")}
                                    </a>
                                }
                            })}
                        </p>
                        <div class="feed-card-actions">
                            <a class="btn btn-small" href="/live">
                                {move || tr("feed.open_live")}
                            </a>
                        </div>
                    </div>
                }
            })}

            {debate.map(|debate| {
                let participants = debate.participant_count.to_string();
                let arguments = debate.argument_count.to_string();
                let creator_href = format!("/users/{}", debate.creator_id);
                let creator_name = debate.creator_name.clone();
                let status_key = format!("debates.status.{}", debate.status);
                view! {
                    <div class="feed-debate">
                        <p class="feed-card-title">
                            <span class="debate-chip">{move || tr("feed.debate_chip")}</span>
                            <span class="feed-kind-chip">{move || tr(&status_key)}</span>
                            <strong dir="auto">{debate.title.clone()}</strong>
                        </p>
                        {(!debate.description.is_empty()).then(|| {
                            view! {
                                <p class="feed-post-body" dir="auto">
                                    {debate.description.clone()}
                                </p>
                            }
                        })}
                        <p class="feed-meta">
                            <a href=creator_href dir="auto">
                                {
                                    let creator_name = creator_name.clone();
                                    move || {
                                        tr_params(
                                            "feed.created_by",
                                            &[("name", creator_name.as_str())],
                                        )
                                    }
                                }
                            </a>
                            {" · "}
                            {
                                let participants = participants.clone();
                                let arguments = arguments.clone();
                                move || {
                                    tr_params(
                                        "feed.debate_meta",
                                        &[
                                            ("participants", participants.as_str()),
                                            ("arguments", arguments.as_str()),
                                        ],
                                    )
                                }
                            }
                        </p>
                        <div class="feed-card-actions">
                            <a class="btn btn-small" href="/debates">
                                {move || tr("feed.open_debates")}
                            </a>
                        </div>
                    </div>
                }
            })}

            {contribution.map(|contribution| {
                let author_href = format!("/users/{}", contribution.author_id);
                let author_name = contribution.author_name.clone();
                let kind_key = format!("contributions.kind.{}", contribution.kind);
                let original_author = contribution.original_author.clone();
                view! {
                    <div class="feed-contribution">
                        <p class="feed-card-title">
                            <span class="contribution-chip">
                                {move || tr("feed.contribution_chip")}
                            </span>
                            <span class="feed-kind-chip">{move || tr(&kind_key)}</span>
                            <strong dir="auto">{contribution.title.clone()}</strong>
                        </p>
                        <p class="feed-meta">
                            <a href=author_href dir="auto">
                                {
                                    let author_name = author_name.clone();
                                    move || {
                                        tr_params(
                                            "feed.contribution_by",
                                            &[("author", author_name.as_str())],
                                        )
                                    }
                                }
                            </a>
                            {(!original_author.is_empty()).then(|| {
                                view! {
                                    {" · "}
                                    <span dir="auto">
                                        {
                                            let original_author = original_author.clone();
                                            move || {
                                                tr_params(
                                                    "feed.original_author",
                                                    &[("name", original_author.as_str())],
                                                )
                                            }
                                        }
                                    </span>
                                }
                            })}
                        </p>
                        <div class="feed-card-actions">
                            <a class="btn btn-small" href="/contributions">
                                {move || tr("feed.open_contributions")}
                            </a>
                        </div>
                    </div>
                }
            })}

            {target_user.map(|target| {
                let href = format!("/users/{}", target.id);
                view! {
                    <p class="feed-card-title">
                        <ActorAvatar name=target.name.clone() />
                        <a href=href dir="auto">
                            {target.name.clone()}
                        </a>
                    </p>
                }
            })}

            {(!has_post).then(|| {
                report.map(|(kind, id)| {
                    view! {
                        <div class="feed-card-actions">
                            <ReportButton target_kind=kind.to_string() target_id=id />
                        </div>
                    }
                })
            })}
        </article>
    }
}

/// Follow/unfollow toggle with pending and localized error state.
/// The label reflects the server-confirmed state only; a failed
/// request leaves the previous state and shows why.
#[component]
fn FollowButton(
    target_kind: &'static str,
    target_id: String,
    initial_following: bool,
) -> impl IntoView {
    let following: RwSignal<bool> = RwSignal::new(initial_following);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let target_id = StoredValue::new(target_id);
    view! {
        <span class="follow-button-wrap">
            <button
                type="button"
                class="btn btn-small"
                data-testid="follow-toggle"
                aria-pressed=move || following.get().to_string()
                disabled=move || pending.get()
                on:click=move |_| {
                    if pending.get() {
                        return;
                    }
                    pending.set(true);
                    error.set(None);
                    let was_following = following.get();
                    spawn_local(async move {
                        let result = if was_following {
                            unfollow_target(target_kind, &target_id.get_value()).await
                        } else {
                            follow_target(target_kind, &target_id.get_value()).await
                        };
                        match result {
                            Ok(()) => following.set(!was_following),
                            Err(err) => error.set(Some(err)),
                        }
                        pending.set(false);
                    });
                }
            >
                {move || {
                    tr(if following.get() {
                        "social.unfollow"
                    } else {
                        "social.follow"
                    })
                }}
            </button>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <span class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </span>
            </Show>
        </span>
    }
}

#[component]
pub fn HomePage() -> impl IntoView {
    let wall: RwSignal<String> = RwSignal::new("discover".to_string());
    let category: RwSignal<String> = RwSignal::new("all".to_string());
    let items: RwSignal<Vec<FeedItem>> = RwSignal::new(Vec::new());
    let next_cursor: RwSignal<Option<String>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let discovery: RwSignal<Option<DiscoveryResponse>> = RwSignal::new(None);
    let discovery_error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let wall_value = wall.get();
        let category_value = category.get();
        let cursor = if append { next_cursor.get() } else { None };
        spawn_local(async move {
            match fetch_feed(&wall_value, &category_value, cursor.as_deref()).await {
                Ok(page) => {
                    error.set(None);
                    next_cursor.set(page.next_cursor);
                    if append {
                        items.update(|current| current.extend(page.items));
                    } else {
                        items.set(page.items);
                    }
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(false);

    let load_discovery: Callback<()> = Callback::new(move |()| {
        spawn_local(async move {
            match fetch_discovery().await {
                Ok(found) => {
                    discovery_error.set(None);
                    discovery.set(Some(found));
                }
                Err(err) => discovery_error.set(Some(err)),
            }
        });
    });
    load_discovery.run(());

    let set_wall = Callback::new(move |value: String| {
        wall.set(value);
        load.run(false);
    });
    let set_category = Callback::new(move |value: String| {
        category.set(value);
        load.run(false);
    });

    view! {
        <section class="home-page" data-testid="home-page">
            <div class="feed-layout">
                <div class="feed-main">
                    <div class="feed-toggle" role="tablist">
                        <button
                            type="button"
                            class="feed-toggle-btn"
                            class:active=move || wall.get() == "discover"
                            data-testid="feed-discover"
                            aria-pressed=move || (wall.get() == "discover").to_string()
                            on:click=move |_| set_wall.run("discover".to_string())
                        >
                            {move || tr("feed.discover")}
                        </button>
                        <button
                            type="button"
                            class="feed-toggle-btn"
                            class:active=move || wall.get() == "following"
                            data-testid="feed-following"
                            aria-pressed=move || (wall.get() == "following").to_string()
                            on:click=move |_| set_wall.run("following".to_string())
                        >
                            {move || tr("feed.following")}
                        </button>
                    </div>
                    <div class="feed-tabs" role="tablist">
                        <For each=move || CATEGORIES.to_vec() key=|c| c.to_string() let:cat>
                            {
                                let cat_value = cat.to_string();
                                let cat_for_click = cat_value.clone();
                                let cat_for_active = cat_value.clone();
                                view! {
                                    <button
                                        type="button"
                                        class="feed-tab"
                                        class:active=move || category.get() == cat_for_active
                                        data-testid=format!("feed-category-{cat}")
                                        aria-pressed=move || {
                                            (category.get() == cat_value).to_string()
                                        }
                                        on:click=move |_| set_category.run(cat_for_click.clone())
                                    >
                                        {category_label(cat)}
                                    </button>
                                }
                            }
                        </For>
                    </div>

                    <PostComposer on_published=Callback::new(move |()| load.run(false)) />

                    <Show
                        when=move || loading.get() && items.get().is_empty()
                        fallback=|| view! { <></> }
                    >
                        <p class="hint" role="status">
                            {move || tr("common.loading")}
                        </p>
                    </Show>
                    <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                        <div class="list-error">
                            <p class="error" role="alert">
                                {move || {
                                    error.get().map(|err| err.message()).unwrap_or_default()
                                }}
                            </p>
                            <button
                                type="button"
                                class="btn btn-small"
                                on:click=move |_| load.run(false)
                            >
                                {move || tr("common.retry")}
                            </button>
                        </div>
                    </Show>
                    <Show
                        when=move || {
                            !loading.get() && error.get().is_none() && items.get().is_empty()
                        }
                        fallback=|| view! { <></> }
                    >
                        <div class="empty-state-card">
                            <Icon kind="activity" />
                            <p>{move || tr("feed.empty")}</p>
                        </div>
                    </Show>

                    <div class="feed-list">
                        <For each=move || items.get() key=feed_item_key let:item>
                            <FeedCard item=item />
                        </For>
                    </div>

                    <Show
                        when=move || next_cursor.get().is_some()
                        fallback=|| view! { <></> }
                    >
                        <button
                            type="button"
                            class="btn"
                            data-testid="feed-load-more"
                            disabled=move || loading.get()
                            on:click=move |_| load.run(true)
                        >
                            {move || tr("feed.load_more")}
                        </button>
                    </Show>
                </div>

                <aside class="feed-rail">
                    <Show
                        when=move || discovery_error.get().is_some()
                        fallback=|| view! { <></> }
                    >
                        <div class="feed-rail-card list-error">
                            <p class="error" role="alert">
                                {move || {
                                    discovery_error
                                        .get()
                                        .map(|err| err.message())
                                        .unwrap_or_default()
                                }}
                            </p>
                            <button
                                type="button"
                                class="btn btn-small"
                                on:click=move |_| load_discovery.run(())
                            >
                                {move || tr("common.retry")}
                            </button>
                        </div>
                    </Show>
                    {move || {
                        discovery.get().map(|found| {
                            let libraries = found.recommended_libraries.clone();
                            let files = found.trending_files.clone();
                            let people = found.suggested_people.clone();
                            let live_now = StoredValue::new(found.live_now.clone());
                            let debates = StoredValue::new(found.active_debates.clone());
                            view! {
                                <div class="feed-rail-card">
                                    <h2>{tr("feed.recommended_libraries")}</h2>
                                    <For
                                        each=move || libraries.clone()
                                        key=|library| library.id.clone()
                                        let:library
                                    >
                                        {
                                            let href = format!("/libraries/{}", library.id);
                                            let members = library.member_count.to_string();
                                            view! {
                                                <div class="feed-rail-row">
                                                    <Icon kind="library" />
                                                    <span>
                                                        <a href=href dir="auto">
                                                            {library.name.clone()}
                                                        </a>
                                                        <span class="feed-meta">
                                                            {
                                                                let members = members.clone();
                                                                move || {
                                                                    tr_params(
                                                                        "libraries.members_count",
                                                                        &[(
                                                                            "count",
                                                                            members.as_str(),
                                                                        )],
                                                                    )
                                                                }
                                                            }
                                                        </span>
                                                    </span>
                                                    <FollowButton
                                                        target_kind="library"
                                                        target_id=library.id.clone()
                                                        initial_following=library.is_following
                                                    />
                                                </div>
                                            }
                                        }
                                    </For>
                                </div>
                                <Show
                                    when=move || !live_now.get_value().is_empty()
                                    fallback=|| view! { <></> }
                                >
                                    <div class="feed-rail-card">
                                        <h2>{tr("feed.live_now")}</h2>
                                        <For
                                            each=move || live_now.get_value()
                                            key=|session| session.id.clone()
                                            let:session
                                        >
                                            {
                                                let viewers = session.viewer_count.to_string();
                                                view! {
                                                    <div class="feed-rail-row">
                                                        <span class="live-badge">
                                                            {tr("feed.live_badge")}
                                                        </span>
                                                        <a href="/live" dir="auto">
                                                            {session.title.clone()}
                                                        </a>
                                                        <span class="feed-meta">
                                                            {
                                                                let viewers = viewers.clone();
                                                                move || {
                                                                    tr_params(
                                                                        "feed.viewers_count",
                                                                        &[(
                                                                            "count",
                                                                            viewers.as_str(),
                                                                        )],
                                                                    )
                                                                }
                                                            }
                                                        </span>
                                                    </div>
                                                }
                                            }
                                        </For>
                                    </div>
                                </Show>
                                <Show
                                    when=move || !debates.get_value().is_empty()
                                    fallback=|| view! { <></> }
                                >
                                    <div class="feed-rail-card">
                                        <h2>{tr("feed.active_debates")}</h2>
                                        <For
                                            each=move || debates.get_value()
                                            key=|debate| debate.id.clone()
                                            let:debate
                                        >
                                            {
                                                let participants =
                                                    debate.participant_count.to_string();
                                                let arguments =
                                                    debate.argument_count.to_string();
                                                view! {
                                                    <div class="feed-rail-row">
                                                        <span class="debate-chip">
                                                            {tr("feed.debate_chip")}
                                                        </span>
                                                        <a href="/debates" dir="auto">
                                                            {debate.title.clone()}
                                                        </a>
                                                        <span class="feed-meta">
                                                            {
                                                                let participants =
                                                                    participants.clone();
                                                                let arguments =
                                                                    arguments.clone();
                                                                move || {
                                                                    tr_params(
                                                                        "feed.debate_meta",
                                                                        &[
                                                                            (
                                                                                "participants",
                                                                                participants
                                                                                    .as_str(),
                                                                            ),
                                                                            (
                                                                                "arguments",
                                                                                arguments.as_str(),
                                                                            ),
                                                                        ],
                                                                    )
                                                                }
                                                            }
                                                        </span>
                                                    </div>
                                                }
                                            }
                                        </For>
                                    </div>
                                </Show>
                                <div class="feed-rail-card">
                                    <h2>{tr("feed.trending_files")}</h2>
                                    <For
                                        each=move || files.clone()
                                        key=|file| file.id.clone()
                                        let:file
                                    >
                                        <NodePreview node=file />
                                    </For>
                                </div>
                                <div class="feed-rail-card">
                                    <h2>{tr("feed.suggested_people")}</h2>
                                    <For
                                        each=move || people.clone()
                                        key=|person| person.id.clone()
                                        let:person
                                    >
                                        {
                                            let href = format!("/users/{}", person.id);
                                            let followers = person.follower_count.to_string();
                                            view! {
                                                <div class="feed-rail-row">
                                                    <ActorAvatar name=person.name.clone() />
                                                    <span>
                                                        <a href=href dir="auto">
                                                            {person.name.clone()}
                                                        </a>
                                                        <span class="feed-meta">
                                                            {
                                                                let followers =
                                                                    followers.clone();
                                                                move || {
                                                                    tr_params(
                                                                        "social.followers_count",
                                                                        &[(
                                                                            "count",
                                                                            followers.as_str(),
                                                                        )],
                                                                    )
                                                                }
                                                            }
                                                        </span>
                                                    </span>
                                                    <FollowButton
                                                        target_kind="user"
                                                        target_id=person.id.clone()
                                                        initial_following=person.is_following
                                                    />
                                                </div>
                                            }
                                        }
                                    </For>
                                </div>
                            }
                        })
                    }}
                </aside>
            </div>
        </section>
    }
}

/// Post details page (`/posts/:id`): the canonical linkable post
/// view — full post, attachments, association link, reactions,
/// and the dedicated comments component. Invisible posts answer
/// `not_found` from the server and render that localized error.
#[component]
pub fn PostPage() -> impl IntoView {
    let params = use_params_map();
    let post_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let post: RwSignal<Option<PostDetailItem>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<String> = Callback::new(move |id: String| {
        loading.set(true);
        spawn_local(async move {
            match get_post(&id).await {
                Ok(found) => {
                    error.set(None);
                    post.set(Some(found));
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    Effect::new(move |_| {
        if let Some(id) = post_id.get() {
            load.run(id);
        }
    });

    view! {
        <section class="post-page" data-testid="post-page">
            <p>
                <a class="btn btn-small" href="/home">
                    {move || tr("common.back")}
                </a>
            </p>
            <Show when=move || loading.get() && post.get().is_none() fallback=|| view! { <></> }>
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <div class="list-error">
                    <p class="error" role="alert">
                        {move || error.get().map(|err| err.message()).unwrap_or_default()}
                    </p>
                    <button
                        type="button"
                        class="btn btn-small"
                        on:click=move |_| {
                            if let Some(id) = post_id.get() {
                                load.run(id);
                            }
                        }
                    >
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            {move || {
                post.get().map(|post| {
                    let author_href = format!("/users/{}", post.author_id);
                    let attachments = post.attachments.clone();
                    let comment_count: RwSignal<i64> = RwSignal::new(post.comment_count);
                    let reaction_count =
                        crate::api::ReactionCountItem::total(&post.reactions);
                    let association = match (post.node_kind.as_deref(), post.node_id.as_ref())
                    {
                        (Some("library"), Some(id)) => {
                            Some((format!("/libraries/{id}"), "post.view_library"))
                        }
                        (Some("file"), Some(id)) => {
                            Some((format!("/files?select={id}"), "post.view_file"))
                        }
                        (Some("folder"), Some(id)) => {
                            Some((format!("/folders/{id}"), "post.view_folder"))
                        }
                        _ => None,
                    };
                    view! {
                        <article class="feed-card" data-testid="post-detail">
                            <header class="feed-card-header">
                                <ActorAvatar name=post.author_name.clone() />
                                <div>
                                    <a href=author_href dir="auto">
                                        {post.author_name.clone()}
                                    </a>
                                    <p class="feed-meta">
                                        <time title=format_datetime_ms(post.created_at)>
                                            {format_relative_now_ms(post.created_at)}
                                        </time>
                                        {(post.updated_at > post.created_at).then(|| {
                                            view! {
                                                {" · "}
                                                {move || tr("post.comment_edited")}
                                            }
                                        })}
                                    </p>
                                </div>
                            </header>
                            <p class="feed-post-body" dir="auto">
                                {post.body.clone()}
                            </p>
                            <For
                                each=move || attachments.clone()
                                key=|attachment| attachment.file_id.clone()
                                let:attachment
                            >
                                <AttachmentPreview attachment=attachment />
                            </For>
                            {association.map(|(href, label_key)| {
                                view! {
                                    <p class="feed-meta">
                                        <a href=href>{move || tr(label_key)}</a>
                                    </p>
                                }
                            })}
                            <div class="feed-card-actions">
                                <ReactionControl
                                    target_kind="post"
                                    target_id=post.id.clone()
                                    initial_count=reaction_count
                                    initial_my_reaction=post.my_reaction.clone()
                                />
                                <span class="feed-meta">
                                    {move || comment_count_label(comment_count.get())}
                                </span>
                                <ReportButton
                                    target_kind="post".to_string()
                                    target_id=post.id.clone()
                                />
                            </div>
                            <PostComments
                                post_id=post.id.clone()
                                on_count_changed=Callback::new(move |count: i64| {
                                    comment_count.set(count)
                                })
                            />
                        </article>
                    }
                })
            }}
        </section>
    }
}

const SEARCH_TYPES: [&str; 9] = [
    "all",
    "files",
    "folders",
    "libraries",
    "people",
    "posts",
    "live",
    "debates",
    "contributions",
];

#[component]
pub fn SearchPage() -> impl IntoView {
    let query: RwSignal<String> = RwSignal::new(String::new());
    let ty: RwSignal<String> = RwSignal::new("all".to_string());
    let hits: RwSignal<Vec<UnifiedHitItem>> = RwSignal::new(Vec::new());
    let next_cursor: RwSignal<Option<String>> = RwSignal::new(None);
    let searched: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let run_search: Callback<bool> = Callback::new(move |append: bool| {
        let q = query.get();
        if q.trim().is_empty() {
            return;
        }
        let ty_value = ty.get();
        let cursor = if append { next_cursor.get() } else { None };
        spawn_local(async move {
            match unified_search(q.trim(), &ty_value, cursor.as_deref()).await {
                Ok(page) => {
                    error.set(None);
                    searched.set(true);
                    next_cursor.set(page.next_cursor);
                    if append {
                        hits.update(|current| current.extend(page.items));
                    } else {
                        hits.set(page.items);
                    }
                }
                Err(err) => error.set(Some(err)),
            }
        });
    });

    view! {
        <section class="search-page" data-testid="search-page">
            <h1>{move || tr("search.title")}</h1>
            <div class="library-create">
                <input
                    type="search"
                    data-testid="unified-search-input"
                    placeholder=move || tr("search.unified_placeholder")
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        if ev.key() == "Enter" {
                            run_search.run(false);
                        }
                    }
                />
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="unified-search-submit"
                    on:click=move |_| run_search.run(false)
                >
                    {move || tr("search.title")}
                </button>
            </div>
            <div class="feed-tabs" role="tablist">
                <For each=move || SEARCH_TYPES.to_vec() key=|t| t.to_string() let:kind>
                    {
                        let kind_value = kind.to_string();
                        let kind_for_click = kind_value.clone();
                        view! {
                            <button
                                type="button"
                                class="feed-tab"
                                class:active=move || ty.get() == kind_value
                                on:click=move |_| {
                                    ty.set(kind_for_click.clone());
                                    run_search.run(false);
                                }
                            >
                                {tr(&format!("search.type.{kind}"))}
                            </button>
                        }
                    }
                </For>
            </div>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <Show
                when=move || searched.get() && hits.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("search.no_results")}</p>
            </Show>
            <div class="feed-list">
                <For
                    each=move || hits.get()
                    key=|hit| format!("{}-{}", hit.kind, hit.id)
                    let:hit
                >
                    {
                        let href = match hit.kind.as_str() {
                            "library" => Some(format!("/libraries/{}", hit.id)),
                            "user" => Some(format!("/users/{}", hit.id)),
                            _ => None,
                        };
                        view! {
                            <article class="feed-card" data-testid="search-hit">
                                <p class="feed-card-line">
                                    <span class="feed-kind-chip">
                                        {tr(&format!("search.type.{}", hit.kind))}
                                    </span>
                                    {match href {
                                        Some(href) => {
                                            view! { <a href=href>{hit.title.clone()}</a> }
                                                .into_any()
                                        }
                                        None => view! { <span>{hit.title.clone()}</span> }.into_any(),
                                    }}
                                </p>
                                <p class="feed-meta" dir="auto">{hit.subtitle.clone()}</p>
                            </article>
                        }
                    }
                </For>
            </div>
            <Show when=move || next_cursor.get().is_some() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn"
                    on:click=move |_| run_search.run(true)
                >
                    {move || tr("feed.load_more")}
                </button>
            </Show>
        </section>
    }
}

/// Maximum attachments per post, mirroring the backend
/// `POST_ATTACHMENTS_MAX`; the server remains the authority.
const POST_ATTACHMENTS_MAX: usize = 10;
/// Attachment-picker scan bound: pages of the caller's files
/// searched per query (100 per page). Documented limit — there is
/// no endpoint enumerating every attachable file (own + public),
/// so the picker searches the caller's own files across all
/// folders and says when the scan was truncated.
const PICKER_MAX_PAGES: usize = 10;
/// Picker results shown at once.
const PICKER_MAX_RESULTS: usize = 20;

/// Reusable post composer (plan §3.2/§5.1): standalone, or
/// associated with a file/folder/library when
/// `node_kind`/`node_id` are given. Attachments are picked from
/// a searchable list of the caller's files (paginated scan, not
/// the old first-50 select), previewed before publishing, and
/// the server enforces ownership/sharing rules — the composer
/// never bypasses them. Publishing is single-flight with
/// success/error feedback.
#[component]
pub fn PostComposer(
    #[prop(optional)] node_kind: Option<String>,
    #[prop(optional)] node_id: Option<String>,
    #[prop(into)] on_published: Callback<()>,
) -> impl IntoView {
    let body: RwSignal<String> = RwSignal::new(String::new());
    let selected: RwSignal<Vec<FileItem>> = RwSignal::new(Vec::new());
    let query: RwSignal<String> = RwSignal::new(String::new());
    let results: RwSignal<Vec<FileItem>> = RwSignal::new(Vec::new());
    let picker_loading: RwSignal<bool> = RwSignal::new(false);
    let picker_error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let picker_truncated: RwSignal<bool> = RwSignal::new(false);
    let picker_generation: RwSignal<u64> = RwSignal::new(0);
    let publishing: RwSignal<bool> = RwSignal::new(false);
    let published: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let context_key = match node_kind.as_deref() {
        Some("library") => Some("post.posting_to_library"),
        Some("file") => Some("post.posting_to_file"),
        Some("folder") => Some("post.posting_to_folder"),
        _ => None,
    };
    let node_kind = StoredValue::new(node_kind);
    let node_id = StoredValue::new(node_id);

    // Search the caller's files by name across cursor pages.
    // A generation counter drops stale scans when the query
    // changes mid-flight.
    let search_files: Callback<String> = Callback::new(move |query_value: String| {
        picker_generation.update(|generation| *generation += 1);
        let generation = picker_generation.get();
        picker_loading.set(true);
        picker_error.set(None);
        picker_truncated.set(false);
        spawn_local(async move {
            let needle = query_value.trim().to_lowercase();
            let mut found: Vec<FileItem> = Vec::new();
            let mut cursor: Option<String> = None;
            let mut failure: Option<ApiError> = None;
            let mut truncated = false;
            for _ in 0..PICKER_MAX_PAGES {
                match list_files_all(None, cursor.as_deref(), Some("updated_at"), Some("desc"))
                    .await
                {
                    Ok(page) => {
                        for item in page.items {
                            if item.is_folder() {
                                continue;
                            }
                            if needle.is_empty() || item.name.to_lowercase().contains(&needle) {
                                found.push(item);
                            }
                        }
                        cursor = page.next_page_token;
                        if found.len() >= PICKER_MAX_RESULTS {
                            truncated = cursor.is_some();
                            break;
                        }
                        if cursor.is_none() {
                            break;
                        }
                    }
                    Err(err) => {
                        failure = Some(err);
                        break;
                    }
                }
            }
            if cursor.is_some() && found.len() < PICKER_MAX_RESULTS {
                truncated = true;
            }
            if picker_generation.get() != generation {
                return;
            }
            found.truncate(PICKER_MAX_RESULTS);
            results.set(found);
            picker_truncated.set(truncated);
            picker_error.set(failure);
            picker_loading.set(false);
        });
    });
    search_files.run(String::new());

    let publish = move |_| {
        let text = body.get();
        if text.trim().is_empty() || publishing.get() {
            return;
        }
        publishing.set(true);
        published.set(false);
        error.set(None);
        let attachment_ids: Vec<String> =
            selected.get().iter().map(|file| file.id.clone()).collect();
        spawn_local(async move {
            match create_post(
                text.trim(),
                node_kind.get_value().as_deref(),
                node_id.get_value().as_deref(),
                &attachment_ids,
            )
            .await
            {
                Ok(_) => {
                    body.set(String::new());
                    selected.set(Vec::new());
                    query.set(String::new());
                    published.set(true);
                    on_published.run(());
                }
                Err(err) => error.set(Some(err)),
            }
            publishing.set(false);
        });
    };

    view! {
        <div class="post-composer feed-card" data-testid="post-composer">
            {context_key.map(|key| {
                view! { <p class="feed-meta">{move || tr(key)}</p> }
            })}
            <textarea
                rows="3"
                dir="auto"
                data-testid="post-composer-body"
                aria-label=move || tr("post.composer_placeholder")
                placeholder=move || tr("post.composer_placeholder")
                prop:value=move || body.get()
                on:input=move |ev| {
                    published.set(false);
                    body.set(event_target_value(&ev));
                }
            ></textarea>

            <Show when=move || !selected.get().is_empty() fallback=|| view! { <></> }>
                <div class="composer-attachments" data-testid="composer-attachments">
                    <p class="feed-meta">{move || tr("post.attach_selected")}</p>
                    <For
                        each=move || selected.get()
                        key=|file| file.id.clone()
                        let:file
                    >
                        {
                            let remove_id = StoredValue::new(file.id.clone());
                            view! {
                                <div class="feed-attachment">
                                    <span class="attachment-badge" aria-hidden="true">
                                        <Icon kind=file_icon_kind(&file.name) />
                                        <span>{file_type_badge(&file.name)}</span>
                                    </span>
                                    <span class="attachment-main">
                                        <span class="attachment-name" dir="auto">
                                            {file.name.clone()}
                                        </span>
                                        <span class="feed-meta">
                                            {format_size(file.size_bytes)}
                                        </span>
                                    </span>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        data-testid="composer-attachment-remove"
                                        aria-label=move || tr("post.attach_remove")
                                        disabled=move || publishing.get()
                                        on:click=move |_| {
                                            selected.update(|files| {
                                                files.retain(|candidate| {
                                                    candidate.id != remove_id.get_value()
                                                })
                                            })
                                        }
                                    >
                                        {move || tr("post.attach_remove")}
                                    </button>
                                </div>
                            }
                        }
                    </For>
                </div>
            </Show>

            <div class="composer-picker">
                <label>
                    {move || tr("post.attach_file")}
                    <input
                        type="search"
                        data-testid="post-composer-attachment-search"
                        placeholder=move || tr("post.attach_search_placeholder")
                        prop:value=move || query.get()
                        on:input=move |ev| {
                            let value = event_target_value(&ev);
                            query.set(value.clone());
                            search_files.run(value);
                        }
                    />
                </label>
                <p class="feed-meta">{move || tr("post.attach_hint")}</p>
                <Show when=move || picker_loading.get() fallback=|| view! { <></> }>
                    <p class="hint" role="status">
                        {move || tr("common.loading")}
                    </p>
                </Show>
                <Show when=move || picker_error.get().is_some() fallback=|| view! { <></> }>
                    <div class="list-error">
                        <p class="error" role="alert">
                            {move || {
                                picker_error
                                    .get()
                                    .map(|err| err.message())
                                    .unwrap_or_default()
                            }}
                        </p>
                        <button
                            type="button"
                            class="btn btn-small"
                            on:click=move |_| search_files.run(query.get())
                        >
                            {move || tr("common.retry")}
                        </button>
                    </div>
                </Show>
                <Show
                    when=move || {
                        !picker_loading.get()
                            && picker_error.get().is_none()
                            && results.get().is_empty()
                    }
                    fallback=|| view! { <></> }
                >
                    <p class="hint">{move || tr("post.attach_no_results")}</p>
                </Show>
                <ul class="composer-picker-results">
                    <For each=move || results.get() key=|file| file.id.clone() let:file>
                        {
                            let candidate = StoredValue::new(file.clone());
                            let candidate_id = file.id.clone();
                            view! {
                                <li>
                                    <button
                                        type="button"
                                        class="composer-picker-item"
                                        data-testid="composer-attachment-option"
                                        disabled=move || {
                                            publishing.get()
                                                || selected.get().len() >= POST_ATTACHMENTS_MAX
                                                || selected
                                                    .get()
                                                    .iter()
                                                    .any(|chosen| chosen.id == candidate_id)
                                        }
                                        on:click=move |_| {
                                            selected.update(|files| {
                                                if files.len() < POST_ATTACHMENTS_MAX
                                                    && !files.iter().any(|chosen| {
                                                        chosen.id == candidate.get_value().id
                                                    })
                                                {
                                                    files.push(candidate.get_value());
                                                }
                                            })
                                        }
                                    >
                                        <Icon kind=file_icon_kind(&file.name) />
                                        <span dir="auto">{file.name.clone()}</span>
                                        <span class="feed-meta">
                                            {format_size(file.size_bytes)}
                                        </span>
                                    </button>
                                </li>
                            }
                        }
                    </For>
                </ul>
                <Show when=move || picker_truncated.get() fallback=|| view! { <></> }>
                    <p class="feed-meta">{move || tr("post.attach_truncated")}</p>
                </Show>
            </div>

            <div class="row-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="post-composer-publish"
                    disabled=move || publishing.get() || body.get().trim().is_empty()
                    on:click=publish
                >
                    {move || {
                        tr(if publishing.get() {
                            "post.publishing"
                        } else {
                            "post.publish"
                        })
                    }}
                </button>
            </div>
            <Show when=move || published.get() fallback=|| view! { <></> }>
                <p class="success" role="status" data-testid="post-published">
                    {move || tr("post.published")}
                </p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
        </div>
    }
}

/// A wall (personal or library) as a feed list with cursor
/// pagination. `path` is the API wall path; `reload_key` bumps to
/// refetch from the top (e.g. after publishing).
#[component]
pub fn WallList(path: String, #[prop(optional)] reload_key: RwSignal<u64>) -> impl IntoView {
    let items: RwSignal<Vec<FeedItem>> = RwSignal::new(Vec::new());
    let next_cursor: RwSignal<Option<String>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let path = StoredValue::new(path);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let cursor = if append { next_cursor.get() } else { None };
        spawn_local(async move {
            match fetch_wall(&path.get_value(), "all", cursor.as_deref()).await {
                Ok(page) => {
                    error.set(None);
                    next_cursor.set(page.next_cursor);
                    if append {
                        items.update(|current| current.extend(page.items));
                    } else {
                        items.set(page.items);
                    }
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    Effect::new(move |_| {
        let _ = reload_key.get();
        load.run(false);
    });

    view! {
        <div class="wall-list" data-testid="wall-list">
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <div class="list-error">
                    <p class="error" role="alert">
                        {move || error.get().map(|err| err.message()).unwrap_or_default()}
                    </p>
                    <button
                        type="button"
                        class="btn btn-small"
                        on:click=move |_| load.run(false)
                    >
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            <Show
                when=move || {
                    !loading.get() && error.get().is_none() && items.get().is_empty()
                }
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("post.wall_empty")}</p>
            </Show>
            <div class="feed-list">
                <For each=move || items.get() key=feed_item_key let:item>
                    <FeedCard item=item />
                </For>
            </div>
            <Show when=move || next_cursor.get().is_some() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn"
                    disabled=move || loading.get()
                    on:click=move |_| load.run(true)
                >
                    {move || tr("feed.load_more")}
                </button>
            </Show>
        </div>
    }
}
