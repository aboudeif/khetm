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
use leptos_router::hooks::{use_location, use_params_map};
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionSummaryItem, DebateSummaryItem, DiscoveryResponse, FeedItem, FileItem,
    LibrarySummaryItem, LiveSummaryItem, PostDetailItem, PostSummaryItem, UnifiedHitItem,
    create_post, fetch_discovery, fetch_feed, fetch_wall, get_post, list_files_all, unified_search,
};
use crate::components::content_social::{
    contribution_kind_key, debate_status_key, live_status_key,
};
use crate::components::icons::Icon;
use crate::components::social::{
    AttachmentPreview, FollowButton, NodePreview, PersonIdentity, PostComments, ReactionControl,
    ReportButton, comment_count_label, file_icon_kind, file_type_badge, sharing_mode_label,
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
                <div>
                    <PersonIdentity
                        user_id=item.actor.id.clone()
                        name=item.actor.name.clone()
                    />
                    <p class="feed-meta">
                        {(!line.is_empty()).then(|| view! { <span>{line}</span> {" · "} })}
                        <time title=format_datetime_ms(created_at)>
                            {format_relative_now_ms(created_at)}
                        </time>
                    </p>
                </div>
            </header>

            {post.map(|post| view! { <PostCardSection post=post /> })}

            {node.map(|node| view! { <NodePreview node=node /> })}

            {library.map(|library| view! { <LibraryCardSection library=library /> })}

            {live.map(|live| view! { <LiveCardSection live=live /> })}

            {debate.map(|debate| view! { <DebateCardSection debate=debate /> })}

            {contribution.map(|contribution| view! { <ContributionCardSection contribution=contribution /> })}

            {target_user.map(|target| {
                view! {
                    <p class="feed-card-title">
                        <PersonIdentity user_id=target.id.clone() name=target.name.clone() />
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

/// One feed-card section as its own component: besides reuse,
/// the component boundary keeps each `view!` type shallow —
/// inlining every section into `FeedCard` made release builds
/// (trunk + workspace) compile for tens of minutes through
/// deeply nested tachys view types.
#[component]
fn PostCardSection(post: PostSummaryItem) -> impl IntoView {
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
}

/// One feed-card section as its own component: besides reuse,
/// the component boundary keeps each `view!` type shallow —
/// inlining every section into `FeedCard` made release builds
/// (trunk + workspace) compile for tens of minutes through
/// deeply nested tachys view types.
#[component]
fn LibraryCardSection(library: LibrarySummaryItem) -> impl IntoView {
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
}

/// One feed-card section as its own component: besides reuse,
/// the component boundary keeps each `view!` type shallow —
/// inlining every section into `FeedCard` made release builds
/// (trunk + workspace) compile for tens of minutes through
/// deeply nested tachys view types.
#[component]
fn LiveCardSection(live: LiveSummaryItem) -> impl IntoView {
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
                <a
                    class="btn btn-small"
                    data-testid="feed-live-open"
                    href=format!("/live/{}", crate::api::url_encode(&live.id))
                >
                    {move || tr("feed.open_live")}
                </a>
            </div>
        </div>
    }
}

/// One feed-card section as its own component: besides reuse,
/// the component boundary keeps each `view!` type shallow —
/// inlining every section into `FeedCard` made release builds
/// (trunk + workspace) compile for tens of minutes through
/// deeply nested tachys view types.
#[component]
fn DebateCardSection(debate: DebateSummaryItem) -> impl IntoView {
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
                <a
                    class="btn btn-small"
                    data-testid="feed-debate-open"
                    href=format!("/debates/{}", crate::api::url_encode(&debate.id))
                >
                    {move || tr("feed.open_debates")}
                </a>
            </div>
        </div>
    }
}

/// One feed-card section as its own component: besides reuse,
/// the component boundary keeps each `view!` type shallow —
/// inlining every section into `FeedCard` made release builds
/// (trunk + workspace) compile for tens of minutes through
/// deeply nested tachys view types.
#[component]
fn ContributionCardSection(contribution: ContributionSummaryItem) -> impl IntoView {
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
                <a
                    class="btn btn-small"
                    data-testid="feed-contribution-open"
                    href=format!(
                        "/contributions/{}",
                        crate::api::url_encode(&contribution.id)
                    )
                >
                    {move || tr("feed.open_contributions")}
                </a>
            </div>
        </div>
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
    // Generation guard (not a loading guard): switching wall or
    // category while a load is in flight must start a fresh load
    // and ignore the stale response, never drop the switch.
    let generation: RwSignal<u64> = RwSignal::new(0);

    let load: Callback<bool> = Callback::new(move |append: bool| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        loading.set(true);
        let wall_value = wall.get();
        let category_value = category.get();
        let cursor = if append { next_cursor.get() } else { None };
        spawn_local(async move {
            let result = fetch_feed(&wall_value, &category_value, cursor.as_deref()).await;
            if generation.get() != mine {
                return;
            }
            match result {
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
            <h1 class="visually-hidden">{move || tr("nav.home")}</h1>
            <div class="feed-layout">
                <div class="feed-main">
                    <div class="feed-toggle">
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
                    <div class="feed-tabs">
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

                <DiscoveryRail
                    discovery=discovery
                    discovery_error=discovery_error
                    on_retry=load_discovery
                />
            </div>
        </section>
    }
}

/// Recommendations rail: recommended libraries, live now,
/// active debates, trending files, suggested people — each row
/// links somewhere real and follow toggles confirm with the
/// server before changing state. Each card is its own component
/// so no single `view!` type grows deep (release-compile time).
#[component]
fn DiscoveryRail(
    discovery: RwSignal<Option<DiscoveryResponse>>,
    discovery_error: RwSignal<Option<ApiError>>,
    #[prop(into)] on_retry: Callback<()>,
) -> impl IntoView {
    view! {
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
                        on:click=move |_| on_retry.run(())
                    >
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            {move || {
                discovery.get().map(|found| {
                    view! {
                        <RailLibraries libraries=found.recommended_libraries.clone() />
                        <RailLive sessions=found.live_now.clone() />
                        <RailDebates debates=found.active_debates.clone() />
                        <RailFiles files=found.trending_files.clone() />
                        <RailPeople people=found.suggested_people.clone() />
                    }
                })
            }}
        </aside>
    }
}

#[component]
fn RailLibraries(libraries: Vec<LibrarySummaryItem>) -> impl IntoView {
    let libraries = StoredValue::new(libraries);
    view! {
        <Show
            when=move || !libraries.get_value().is_empty()
            fallback=|| view! { <></> }
        >
        <div class="feed-rail-card">
            <div class="feed-rail-header">
                <h2>{move || tr("feed.recommended_libraries")}</h2>
                <a class="btn btn-small" href="/libraries">
                    {move || tr("content.see_all")}
                </a>
            </div>
            <For each=move || libraries.get_value() key=|library| library.id.clone() let:library>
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
                                    {move || {
                                        tr_params(
                                            "libraries.members_count",
                                            &[("count", members.as_str())],
                                        )
                                    }}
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
        </Show>
    }
}

#[component]
fn RailLive(sessions: Vec<LiveSummaryItem>) -> impl IntoView {
    let sessions = StoredValue::new(sessions);
    view! {
        <Show when=move || !sessions.get_value().is_empty() fallback=|| view! { <></> }>
            <div class="feed-rail-card">
                <div class="feed-rail-header">
                    <h2>{move || tr("feed.live_now")}</h2>
                    <a class="btn btn-small" href="/live">
                        {move || tr("content.see_all")}
                    </a>
                </div>
                <For each=move || sessions.get_value() key=|session| session.id.clone() let:session>
                    {
                        let viewers = session.viewer_count.to_string();
                        let href = format!(
                            "/live/{}",
                            crate::api::url_encode(&session.id)
                        );
                        let host_name = session.host_name.clone();
                        view! {
                            <div class="feed-rail-row">
                                <span class="live-badge">{move || tr("feed.live_badge")}</span>
                                <a href=href dir="auto" data-testid="rail-live-open">
                                    {session.title.clone()}
                                </a>
                                <span class="feed-meta" dir="auto">{host_name}</span>
                                <span class="feed-meta">
                                    {move || {
                                        tr_params(
                                            "feed.viewers_count",
                                            &[("count", viewers.as_str())],
                                        )
                                    }}
                                </span>
                            </div>
                        }
                    }
                </For>
            </div>
        </Show>
    }
}

#[component]
fn RailDebates(debates: Vec<DebateSummaryItem>) -> impl IntoView {
    let debates = StoredValue::new(debates);
    view! {
        <Show when=move || !debates.get_value().is_empty() fallback=|| view! { <></> }>
            <div class="feed-rail-card">
                <div class="feed-rail-header">
                    <h2>{move || tr("feed.active_debates")}</h2>
                    <a class="btn btn-small" href="/debates">
                        {move || tr("content.see_all")}
                    </a>
                </div>
                <For each=move || debates.get_value() key=|debate| debate.id.clone() let:debate>
                    {
                        let participants = debate.participant_count.to_string();
                        let arguments = debate.argument_count.to_string();
                        let href = format!(
                            "/debates/{}",
                            crate::api::url_encode(&debate.id)
                        );
                        let creator_name = debate.creator_name.clone();
                        view! {
                            <div class="feed-rail-row">
                                <span class="debate-chip">{move || tr("feed.debate_chip")}</span>
                                <a href=href dir="auto" data-testid="rail-debate-open">
                                    {debate.title.clone()}
                                </a>
                                <span class="feed-meta" dir="auto">{creator_name}</span>
                                <span class="feed-meta">
                                    {move || {
                                        tr_params(
                                            "feed.debate_meta",
                                            &[
                                                ("participants", participants.as_str()),
                                                ("arguments", arguments.as_str()),
                                            ],
                                        )
                                    }}
                                </span>
                            </div>
                        }
                    }
                </For>
            </div>
        </Show>
    }
}

#[component]
fn RailFiles(files: Vec<crate::api::NodeSummaryItem>) -> impl IntoView {
    let files = StoredValue::new(files);
    view! {
        <Show when=move || !files.get_value().is_empty() fallback=|| view! { <></> }>
            <div class="feed-rail-card">
                <div class="feed-rail-header">
                    <h2>{move || tr("feed.trending_files")}</h2>
                    <a class="btn btn-small" href="/search?type=files">
                        {move || tr("content.see_all")}
                    </a>
                </div>
                <For each=move || files.get_value() key=|file| file.id.clone() let:file>
                    <NodePreview node=file />
                </For>
            </div>
        </Show>
    }
}

#[component]
fn RailPeople(people: Vec<crate::api::SuggestedPersonItem>) -> impl IntoView {
    let people = StoredValue::new(people);
    view! {
        <Show when=move || !people.get_value().is_empty() fallback=|| view! { <></> }>
        <div class="feed-rail-card">
            <div class="feed-rail-header">
                <h2>{move || tr("feed.suggested_people")}</h2>
                <a class="btn btn-small" href="/search?type=people">
                    {move || tr("content.see_all")}
                </a>
            </div>
            <For each=move || people.get_value() key=|person| person.id.clone() let:person>
                {
                    let followers = person.follower_count.to_string();
                    view! {
                        <div class="feed-rail-row">
                            <span>
                                <PersonIdentity
                                    user_id=person.id.clone()
                                    name=person.name.clone()
                                />
                                <span class="feed-meta">
                                    {move || {
                                        tr_params(
                                            "social.followers_count",
                                            &[("count", followers.as_str())],
                                        )
                                    }}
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
        </Show>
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
                            Some((format!("/content/{id}"), "post.view_file"))
                        }
                        (Some("folder"), Some(id)) => {
                            Some((format!("/content/{id}"), "post.view_folder"))
                        }
                        _ => None,
                    };
                    view! {
                        <article class="feed-card" data-testid="post-detail">
                            <header class="feed-card-header">
                                <div>
                                    <PersonIdentity
                                        user_id=post.author_id.clone()
                                        name=post.author_name.clone()
                                    />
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

/// Destination for every kind the backend's unified search
/// actually returns (`UnifiedType`/`UnifiedHit` in
/// `services/discovery.rs`): file, folder, library, user, post,
/// live_session, debate, contribution. Unknown kinds get no
/// link rather than a guessed destination. Each destination
/// re-checks visibility server-side.
pub fn search_hit_href(kind: &str, id: &str) -> Option<String> {
    let id = crate::api::url_encode(id);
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

/// Localized chip key for a search hit kind; unknown kinds never
/// render raw.
pub fn search_hit_kind_key(kind: &str) -> &'static str {
    match kind {
        "file" => "search.type.file",
        "folder" => "search.type.folder",
        "library" => "search.type.library",
        "user" => "search.type.user",
        "post" => "search.type.post",
        "live_session" => "search.type.live_session",
        "debate" => "search.type.debate",
        "contribution" => "search.type.contribution",
        _ => "search.type.unknown",
    }
}

/// Split a hit subtitle into an optional localized prefix key
/// plus the remaining free text. The backend's thin hits encode
/// `"{status} · {host}"` (live), `"{status} · {creator}"`
/// (debate), `"{kind} · {author}"` (contribution) and
/// `"{count} followers"` (people without a bio) — documented
/// thin-hit gaps; the structured prefix is localized here and
/// the person's name/bio/description renders as returned. File
/// subtitles carry a raw category and are not rendered (the
/// node summary's sharing mode/size render instead).
pub fn search_hit_subtitle(hit: &UnifiedHitItem) -> (Option<&'static str>, String) {
    match hit.kind.as_str() {
        "live_session" => split_status_subtitle(&hit.subtitle, live_status_key),
        "debate" => split_status_subtitle(&hit.subtitle, debate_status_key),
        "contribution" => split_status_subtitle(&hit.subtitle, contribution_kind_key),
        "user" => match hit.subtitle.strip_suffix(" followers") {
            Some(count) if count.chars().all(|ch| ch.is_ascii_digit()) => {
                (Some("social.followers_count"), count.to_string())
            }
            _ => (None, hit.subtitle.clone()),
        },
        "file" | "folder" => (None, String::new()),
        _ => (None, hit.subtitle.clone()),
    }
}

fn split_status_subtitle(
    subtitle: &str,
    key_of: fn(&str) -> &'static str,
) -> (Option<&'static str>, String) {
    match subtitle.split_once(" · ") {
        Some((prefix, rest)) => (Some(key_of(prefix)), rest.to_string()),
        None => (None, subtitle.to_string()),
    }
}

/// Unified search (`/search`, also the Discover destination):
/// type filters over the backend `UnifiedType` catalog, cursor
/// pagination, typed navigable results for every returned kind,
/// and loading/empty/error states. Access filtering is entirely
/// server-side; no private snippet can render here because the
/// endpoint never returns one.
#[component]
pub fn SearchPage() -> impl IntoView {
    // The discovery rail's "see all" links preset the type
    // filter (`/search?type=people`); unknown values fall back
    // to all types.
    let location = use_location();
    let initial_type = location
        .search
        .get_untracked()
        .trim_start_matches('?')
        .split('&')
        .find_map(|pair| pair.strip_prefix("type="))
        .filter(|value| SEARCH_TYPES.contains(value))
        .unwrap_or("all")
        .to_string();
    let query: RwSignal<String> = RwSignal::new(String::new());
    let ty: RwSignal<String> = RwSignal::new(initial_type);
    let hits: RwSignal<Vec<UnifiedHitItem>> = RwSignal::new(Vec::new());
    let next_cursor: RwSignal<Option<String>> = RwSignal::new(None);
    let searched: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);

    let run_search: Callback<bool> = Callback::new(move |append: bool| {
        let q = query.get();
        if q.trim().is_empty() || loading.get() {
            return;
        }
        generation.update(|value| *value += 1);
        let mine = generation.get();
        let ty_value = ty.get();
        let cursor = if append { next_cursor.get() } else { None };
        loading.set(true);
        spawn_local(async move {
            let result = unified_search(q.trim(), &ty_value, cursor.as_deref()).await;
            if generation.get() != mine {
                return;
            }
            match result {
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
            loading.set(false);
        });
    });

    view! {
        <section class="search-page" data-testid="search-page">
            <h1>{move || tr("search.title")}</h1>
            <p class="page-subtitle">{move || tr("search.subtitle")}</p>
            <div class="library-create">
                <input
                    type="search"
                    data-testid="unified-search-input"
                    aria-label=move || tr("search.unified_placeholder")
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
                    disabled=move || loading.get() || query.get().trim().is_empty()
                    on:click=move |_| run_search.run(false)
                >
                    {move || {
                        tr(if loading.get() {
                            "search.searching"
                        } else {
                            "search.title"
                        })
                    }}
                </button>
            </div>
            <div class="feed-tabs">
                <For each=move || SEARCH_TYPES.to_vec() key=|t| t.to_string() let:kind>
                    {
                        let kind_value = kind.to_string();
                        let kind_for_click = kind_value.clone();
                        let kind_for_active = kind_value.clone();
                        view! {
                            <button
                                type="button"
                                class="feed-tab"
                                class:active=move || ty.get() == kind_for_active
                                data-testid=format!("search-filter-{kind}")
                                aria-pressed=move || {
                                    (ty.get() == kind_value).to_string()
                                }
                                on:click=move |_| {
                                    ty.set(kind_for_click.clone());
                                    run_search.run(false);
                                }
                            >
                                {move || tr(&format!("search.type.{kind}"))}
                            </button>
                        }
                    }
                </For>
            </div>
            <Show when=move || loading.get() fallback=|| view! { <></> }>
                <p class="hint" role="status">{move || tr("search.searching")}</p>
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
                        on:click=move |_| run_search.run(false)
                    >
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            <Show
                when=move || {
                    searched.get()
                        && !loading.get()
                        && error.get().is_none()
                        && hits.get().is_empty()
                }
                fallback=|| view! { <></> }
            >
                <div class="empty-state-card" data-testid="search-empty">
                    <p>{move || tr("search.no_results")}</p>
                </div>
            </Show>
            <div class="feed-list">
                <For
                    each=move || hits.get()
                    key=|hit| format!("{}-{}", hit.kind, hit.id)
                    let:hit
                >
                    <SearchHitCard hit=hit />
                </For>
            </div>
            <Show when=move || next_cursor.get().is_some() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn"
                    data-testid="search-load-more"
                    disabled=move || loading.get()
                    on:click=move |_| run_search.run(true)
                >
                    {move || tr("feed.load_more")}
                </button>
            </Show>
        </section>
    }
}

/// One typed search result: kind chip, navigable title, and the
/// metadata the thin hit actually carries (localized status/
/// kind prefix + name for live/debate/contribution, sharing
/// mode + size for nodes, members for libraries, bio/followers
/// for people, author for posts) plus the creation time.
#[component]
fn SearchHitCard(hit: UnifiedHitItem) -> impl IntoView {
    let href = search_hit_href(&hit.kind, &hit.id);
    let kind_key = search_hit_kind_key(&hit.kind);
    let (prefix_key, subtitle) = search_hit_subtitle(&hit);
    let node_meta = hit.node.as_ref().map(|node| {
        let sharing = sharing_mode_label(&node.sharing_mode);
        let size = node
            .size_bytes
            .filter(|size| *size >= 0)
            .map(|size| format_size(size as u64));
        (sharing, size)
    });
    let library_members = hit
        .library
        .as_ref()
        .map(|library| library.member_count.to_string());
    let created_at = hit.created_at;
    view! {
        <article class="feed-card" data-testid="search-hit">
            <p class="feed-card-title">
                <span class="feed-kind-chip">{move || tr(kind_key)}</span>
                {match href {
                    Some(href) => view! {
                        <a href=href dir="auto" data-testid="search-hit-link">
                            {hit.title.clone()}
                        </a>
                    }
                        .into_any(),
                    None => view! {
                        <span dir="auto">{hit.title.clone()}</span>
                    }
                        .into_any(),
                }}
            </p>
            {(!subtitle.is_empty() || prefix_key.is_some()).then(|| view! {
                <p class="feed-meta" dir="auto">
                    {match prefix_key {
                        Some("social.followers_count") => {
                            let count = subtitle.clone();
                            view! {
                                {move || {
                                    tr_params(
                                        "social.followers_count",
                                        &[("count", count.as_str())],
                                    )
                                }}
                            }
                                .into_any()
                        }
                        Some(key) => {
                            let rest = subtitle.clone();
                            view! {
                                {move || tr(key)}
                                {" · "}
                                <span>{rest}</span>
                            }
                                .into_any()
                        }
                        None => view! { <span>{subtitle.clone()}</span> }.into_any(),
                    }}
                </p>
            })}
            {node_meta.map(|(sharing, size)| view! {
                <p class="feed-meta">
                    {sharing}
                    {size.map(|size| view! { {" · "} {size} })}
                </p>
            })}
            {library_members.map(|members| view! {
                <p class="feed-meta">
                    {move || {
                        tr_params(
                            "libraries.members_count",
                            &[("count", members.as_str())],
                        )
                    }}
                </p>
            })}
            {(created_at > 0).then(|| view! {
                <p class="feed-meta">
                    <time title=format_datetime_ms(created_at)>
                        {format_relative_now_ms(created_at)}
                    </time>
                </p>
            })}
        </article>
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

            <SelectedAttachments selected=selected publishing=publishing />

            <AttachmentPicker
                selected=selected
                query=query
                results=results
                picker_loading=picker_loading
                picker_error=picker_error
                picker_truncated=picker_truncated
                publishing=publishing
                search_files=search_files
            />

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

/// Selected-attachment preview (own component: view-type depth).
#[component]
fn SelectedAttachments(
    selected: RwSignal<Vec<FileItem>>,
    publishing: RwSignal<bool>,
) -> impl IntoView {
    view! {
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
    }
}

/// Searchable attachment picker (own component: view-type depth).
#[component]
fn AttachmentPicker(
    selected: RwSignal<Vec<FileItem>>,
    query: RwSignal<String>,
    results: RwSignal<Vec<FileItem>>,
    picker_loading: RwSignal<bool>,
    picker_error: RwSignal<Option<ApiError>>,
    picker_truncated: RwSignal<bool>,
    publishing: RwSignal<bool>,
    #[prop(into)] search_files: Callback<String>,
) -> impl IntoView {
    view! {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(kind: &str, subtitle: &str) -> UnifiedHitItem {
        UnifiedHitItem {
            kind: kind.to_string(),
            id: "x1".to_string(),
            title: "Title".to_string(),
            subtitle: subtitle.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn every_backend_search_kind_is_navigable() {
        assert_eq!(search_hit_href("file", "a").as_deref(), Some("/content/a"));
        assert_eq!(
            search_hit_href("folder", "a").as_deref(),
            Some("/content/a")
        );
        assert_eq!(
            search_hit_href("library", "a").as_deref(),
            Some("/libraries/a")
        );
        assert_eq!(search_hit_href("user", "a").as_deref(), Some("/users/a"));
        assert_eq!(search_hit_href("post", "a").as_deref(), Some("/posts/a"));
        assert_eq!(
            search_hit_href("live_session", "a").as_deref(),
            Some("/live/a")
        );
        assert_eq!(
            search_hit_href("debate", "a").as_deref(),
            Some("/debates/a")
        );
        assert_eq!(
            search_hit_href("contribution", "a").as_deref(),
            Some("/contributions/a")
        );
        assert_eq!(search_hit_href("bogus", "a"), None);
        assert_eq!(search_hit_kind_key("bogus"), "search.type.unknown");
    }

    #[test]
    fn thin_hit_subtitles_localize_their_structured_prefix() {
        assert_eq!(
            search_hit_subtitle(&hit("live_session", "live · Host Name")),
            (Some("live.status.live"), "Host Name".to_string())
        );
        assert_eq!(
            search_hit_subtitle(&hit("debate", "closed · Creator")),
            (Some("debates.status.closed"), "Creator".to_string())
        );
        assert_eq!(
            search_hit_subtitle(&hit("contribution", "correction · Author")),
            (Some("contributions.kind.correction"), "Author".to_string())
        );
        assert_eq!(
            search_hit_subtitle(&hit("user", "12 followers")),
            (Some("social.followers_count"), "12".to_string())
        );
        assert_eq!(
            search_hit_subtitle(&hit("user", "A bio")),
            (None, "A bio".to_string())
        );
        // Raw file categories never render.
        assert_eq!(
            search_hit_subtitle(&hit("file", "document")),
            (None, String::new())
        );
    }
}
