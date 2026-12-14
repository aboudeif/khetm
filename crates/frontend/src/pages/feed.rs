//! Home feed (`/home`) and unified search (`/search`) — Stage 3
//! surfaces, following the UI reference: Discover/Following
//! toggle, category tabs, feed cards, and a recommendations rail.
//!
//! Authorization is the server's; these pages only render what
//! the API returns (visibility is re-evaluated server-side on
//! every read).

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, DiscoveryResponse, FeedItem, UnifiedHitItem, fetch_discovery, fetch_feed,
    follow_target, unified_search,
};
use crate::components::icons::Icon;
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

fn activity_line(item: &FeedItem) -> String {
    let actor = item.actor.name.clone();
    match item.activity_type.as_str() {
        "post_created" => tr_params("feed.activity.post_created", &[("actor", actor.as_str())]),
        "library_created" => {
            let library = item
                .library
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_default();
            tr_params(
                "feed.activity.library_created",
                &[("actor", actor.as_str()), ("library", library.as_str())],
            )
        }
        "library_joined" => {
            let library = item
                .library
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_default();
            tr_params(
                "feed.activity.library_joined",
                &[("actor", actor.as_str()), ("library", library.as_str())],
            )
        }
        "library_content_added" => {
            let library = item
                .library
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_default();
            tr_params(
                "feed.activity.library_content_added",
                &[("actor", actor.as_str()), ("library", library.as_str())],
            )
        }
        "file_shared" => tr_params("feed.activity.file_shared", &[("actor", actor.as_str())]),
        "follow_created" => {
            let target = item
                .target_user
                .as_ref()
                .map(|u| u.name.clone())
                .or_else(|| item.library.as_ref().map(|l| l.name.clone()))
                .or_else(|| item.node.as_ref().map(|n| n.name.clone()))
                .unwrap_or_default();
            tr_params(
                "feed.activity.follow_created",
                &[("actor", actor.as_str()), ("target", target.as_str())],
            )
        }
        _ => actor,
    }
}

#[component]
fn FeedCard(item: FeedItem) -> impl IntoView {
    let line = activity_line(&item);
    let actor_href = format!("/users/{}", item.actor.id);
    let library = item.library.clone();
    let post = item.post.clone();
    let node = item.node.clone();
    view! {
        <article class="feed-card" data-testid="feed-card">
            <p class="feed-card-line">
                <a href=actor_href>{item.actor.name.clone()}</a>
                {" "}
                <span>{line}</span>
            </p>
            {post.map(|post| {
                let attachments = post.attachments.clone();
                view! {
                    <div class="feed-post">
                        <p class="feed-post-body" dir="auto">{post.body.clone()}</p>
                        <For each=move || attachments.clone() key=|a| a.file_id.clone() let:attachment>
                            <div class="feed-attachment">
                                <Icon kind="file" />
                                <span>{attachment.name.clone()}</span>
                            </div>
                        </For>
                        <p class="feed-meta">
                            {
                                let reactions = post.reaction_count.to_string();
                                let comments = post.comment_count.to_string();
                                tr_params(
                                    "feed.post_meta",
                                    &[
                                        ("reactions", reactions.as_str()),
                                        ("comments", comments.as_str()),
                                    ],
                                )
                            }
                        </p>
                    </div>
                }
            })}
            {node.map(|node| {
                view! {
                    <div class="feed-attachment">
                        <Icon kind="file" />
                        <span>{node.name.clone()}</span>
                        {node
                            .size_bytes
                            .map(|size| {
                                view! {
                                    <span class="feed-meta">
                                        {format!("{} KB", size / 1024)}
                                    </span>
                                }
                            })}
                    </div>
                }
            })}
            {library.map(|library| {
                let href = format!("/libraries/{}", library.id);
                view! {
                    <p class="feed-meta">
                        <a href=href>{library.name.clone()}</a>
                        {" · "}
                        {
                            let count = library.member_count.to_string();
                            tr_params("libraries.members_count", &[("count", count.as_str())])
                        }
                    </p>
                }
            })}
        </article>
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

    let load: Callback<bool> = Callback::new(move |append: bool| {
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

    spawn_local(async move {
        if let Ok(found) = fetch_discovery().await {
            discovery.set(Some(found));
        }
    });

    let set_wall = Callback::new(move |value: String| {
        wall.set(value);
        load.run(false);
    });
    let set_category = Callback::new(move |value: String| {
        category.set(value);
        load.run(false);
    });
    let follow_library = Callback::new(move |id: String| {
        spawn_local(async move {
            let _ = follow_target("library", &id).await;
        });
    });
    let follow_person = Callback::new(move |id: String| {
        spawn_local(async move {
            let _ = follow_target("user", &id).await;
        });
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
                            on:click=move |_| set_wall.run("discover".to_string())
                        >
                            {move || tr("feed.discover")}
                        </button>
                        <button
                            type="button"
                            class="feed-toggle-btn"
                            class:active=move || wall.get() == "following"
                            data-testid="feed-following"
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
                                view! {
                                    <button
                                        type="button"
                                        class="feed-tab"
                                        class:active=move || category.get() == cat_value
                                        on:click=move |_| set_category.run(cat_for_click.clone())
                                    >
                                        {category_label(cat)}
                                    </button>
                                }
                            }
                        </For>
                    </div>

                    <Show
                        when=move || loading.get() && items.get().is_empty()
                        fallback=|| view! { <></> }
                    >
                        <p class="hint">{move || tr("common.loading")}</p>
                    </Show>
                    <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                        <p class="error" role="alert">
                            {move || error.get().map(|err| err.message()).unwrap_or_default()}
                        </p>
                    </Show>
                    <Show
                        when=move || !loading.get() && items.get().is_empty()
                        fallback=|| view! { <></> }
                    >
                        <div class="empty-state-card">
                            <Icon kind="activity" />
                            <p>{move || tr("feed.empty")}</p>
                        </div>
                    </Show>

                    <div class="feed-list">
                        <For each=move || items.get() key=|item| item.id.clone() let:item>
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
                            on:click=move |_| load.run(true)
                        >
                            {move || tr("feed.load_more")}
                        </button>
                    </Show>
                </div>

                <aside class="feed-rail">
                    {move || {
                        discovery.get().map(|found| {
                            let libraries = found.recommended_libraries.clone();
                            let files = found.trending_files.clone();
                            let people = found.suggested_people.clone();
                            view! {
                                <div class="feed-rail-card">
                                    <h2>{tr("feed.recommended_libraries")}</h2>
                                    <For
                                        each=move || libraries.clone()
                                        key=|l| l.id.clone()
                                        let:library
                                    >
                                        {
                                            let href = format!("/libraries/{}", library.id);
                                            // StoredValue is Copy, so the Show
                                            // children closure stays Fn.
                                            let id = StoredValue::new(library.id.clone());
                                            let members = library.member_count.to_string();
                                            view! {
                                                <div class="feed-rail-row">
                                                    <a href=href>{library.name.clone()}</a>
                                                    <span class="feed-meta">
                                                        {tr_params(
                                                            "libraries.members_count",
                                                            &[(
                                                                "count",
                                                                members.as_str(),
                                                            )],
                                                        )}
                                                    </span>
                                                    <Show
                                                        when=move || !library.is_following
                                                        fallback=|| view! { <></> }
                                                    >
                                                        <button
                                                            type="button"
                                                            class="btn btn-small"
                                                            on:click=move |_| {
                                                                follow_library.run(id.get_value())
                                                            }
                                                        >
                                                            {tr("social.follow")}
                                                        </button>
                                                    </Show>
                                                </div>
                                            }
                                        }
                                    </For>
                                </div>
                                <div class="feed-rail-card">
                                    <h2>{tr("feed.trending_files")}</h2>
                                    <For each=move || files.clone() key=|f| f.id.clone() let:file>
                                        <div class="feed-rail-row">
                                            <Icon kind="file" />
                                            <span>{file.name.clone()}</span>
                                        </div>
                                    </For>
                                </div>
                                <div class="feed-rail-card">
                                    <h2>{tr("feed.suggested_people")}</h2>
                                    <For
                                        each=move || people.clone()
                                        key=|p| p.id.clone()
                                        let:person
                                    >
                                        {
                                            let href = format!("/users/{}", person.id);
                                            let id = person.id.clone();
                                            let followers = person.follower_count.to_string();
                                            view! {
                                                <div class="feed-rail-row">
                                                    <a href=href>{person.name.clone()}</a>
                                                    <span class="feed-meta">
                                                        {tr_params(
                                                            "social.followers_count",
                                                            &[(
                                                                "count",
                                                                followers.as_str(),
                                                            )],
                                                        )}
                                                    </span>
                                                    <button
                                                        type="button"
                                                        class="btn btn-small"
                                                        on:click=move |_| {
                                                            follow_person.run(id.clone())
                                                        }
                                                    >
                                                        {tr("social.follow")}
                                                    </button>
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

const SEARCH_TYPES: [&str; 6] = ["all", "files", "folders", "libraries", "people", "posts"];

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
