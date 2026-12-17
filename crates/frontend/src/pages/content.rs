//! Content page (`/content/:id`, Phase UI-4): one file or folder
//! with its social context — preview, owner and attribution,
//! sharing mode and server-reported capabilities, follow (files),
//! related posts with the composer entry point, contributions,
//! live sessions, debates, file comments and file activity.
//!
//! This extends the existing preview/details experience; it does
//! not replace the file-management engine (`FileBrowser` +
//! `NodeDialogs` keep every management action, and the inspector
//! details tab links here). Authorization is the server's: the
//! node DTO loads through `GET /nodes/{id}` (invisible nodes
//! answer not-found and render that localized error with no
//! metadata), capabilities render exactly as reported, and every
//! section list is visibility-filtered by its endpoint.
//!
//! Wave 1 closed the old backend gaps: the node DTO carries
//! owner identity, follow state and follower count, related
//! posts include attachment-associated posts, and
//! `GET /nodes/{kind}/{id}/libraries` powers the In Libraries
//! section and the relationship map. Folder comments/activity
//! remain file-only (unresolved product decision).

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, Capabilities, FileItem, LibrarySummaryItem, add_favorite, add_favorite_folder,
    get_file, list_node_libraries, remove_favorite, remove_favorite_folder, use_session,
    use_session_resolved,
};
use crate::components::activity::ActivityTimeline;
use crate::components::comments::CommentsPanel;
use crate::components::content_social::{
    ContributionsSection, DebatesSection, LiveSection, RelatedPostsSection,
};
use crate::components::dialogs::{DocumentPreview, NodeDetailsGrid};
use crate::components::icons::Icon;
use crate::components::relationship_map::{MapNode, RelationshipMap};
use crate::components::share_dialog::RightsSection;
use crate::components::social::{
    FollowButton, PersonIdentity, ReportButton, file_icon_kind, file_type_badge, sharing_mode_label,
};
use crate::components::states::{EmptyState, ErrorState, LoadMore, LoadingState};
use crate::format::format_size;
use crate::i18n::{tr, tr_params};

/// Locale keys for the capabilities the server reports as
/// available. Read is always present: the DTO only loads for a
/// caller the permission engine lets read the node. Nothing is
/// inferred from the sharing-mode label.
pub fn capability_keys(capabilities: &Capabilities) -> Vec<&'static str> {
    let mut keys = vec!["content.capability.read"];
    if capabilities.can_download {
        keys.push("content.capability.download");
    }
    if capabilities.can_comment {
        keys.push("content.capability.comment");
    }
    if capabilities.can_broadcast {
        keys.push("content.capability.broadcast");
    }
    if capabilities.can_debate {
        keys.push("content.capability.debate");
    }
    if capabilities.can_print {
        keys.push("content.capability.print");
    }
    if capabilities.can_favorite {
        keys.push("content.capability.favorite");
    }
    if capabilities.can_share {
        keys.push("content.capability.share");
    }
    if capabilities.can_rename {
        keys.push("content.capability.rename");
    }
    if capabilities.can_move {
        keys.push("content.capability.move");
    }
    if capabilities.can_delete {
        keys.push("content.capability.delete");
    }
    if capabilities.can_restore {
        keys.push("content.capability.restore");
    }
    keys
}

/// Content page shell: loads the node once per id (generation
/// guarded, so a stale fetch never overwrites a newer one and
/// form state inside the body is never disposed by a refresh).
#[component]
pub fn ContentPage() -> impl IntoView {
    let params = use_params_map();
    let node_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let node: RwSignal<Option<FileItem>> = RwSignal::new(None);
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let generation: RwSignal<u64> = RwSignal::new(0);

    let load: Callback<String> = Callback::new(move |id: String| {
        generation.update(|value| *value += 1);
        let mine = generation.get();
        loading.set(true);
        spawn_local(async move {
            let result = get_file(&id).await;
            if generation.get() != mine {
                return;
            }
            match result {
                Ok(found) => {
                    error.set(None);
                    node.set(Some(found));
                }
                Err(err) => {
                    node.set(None);
                    error.set(Some(err));
                }
            }
            loading.set(false);
        });
    });
    Effect::new(move |_| {
        if let Some(id) = node_id.get() {
            // A new id starts from a clean slate; the same id
            // never reloads under the mounted body.
            if node.get_untracked().as_ref().map(|item| item.id.as_str()) != Some(id.as_str()) {
                node.set(None);
                error.set(None);
                load.run(id);
            }
        }
    });

    view! {
        <section class="content-page" data-testid="content-page">
            <p>
                <a class="btn btn-small" href="/home">{move || tr("common.back")}</a>
            </p>
            <Show when=move || loading.get() && node.get().is_none() fallback=|| view! { <></> }>
                <p class="hint" role="status">{move || tr("common.loading")}</p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <div class="list-error" data-testid="content-error">
                    <p class="error" role="alert">
                        {move || error.get().map(|err| err.message()).unwrap_or_default()}
                    </p>
                    <button
                        type="button"
                        class="btn btn-small"
                        on:click=move |_| {
                            if let Some(id) = node_id.get() {
                                load.run(id);
                            }
                        }
                    >
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            {move || node.get().map(|item| view! { <ContentBody node=item /> })}
        </section>
    }
}

/// The mounted content experience for one loaded node. Split
/// into small components (UI-2 view-type-depth lesson).
#[component]
fn ContentBody(node: FileItem) -> impl IntoView {
    let node_kind = if node.is_folder() { "folder" } else { "file" }.to_string();
    let is_folder = node.is_folder();
    let header_node = StoredValue::new(node.clone());
    let about_node = StoredValue::new(node.clone());
    let posts_kind = node_kind.clone();
    let posts_id = node.id.clone();
    let contributions_kind = node_kind.clone();
    let contributions_id = node.id.clone();
    let live_kind = node_kind.clone();
    let live_id = node.id.clone();
    let debates_kind = node_kind.clone();
    let debates_id = node.id.clone();
    let comments_id = node.id.clone();
    let activity_id = node.id.clone();
    let libraries_kind = node_kind.clone();
    let libraries_id = node.id.clone();
    let map_node = node.clone();
    let can_broadcast = node.capabilities.can_broadcast;
    let can_debate = node.capabilities.can_debate;
    view! {
        <ContentHeader node=header_node.get_value() />
        <ContentAbout node=about_node.get_value() />
        <InLibrariesSection
            node_kind=libraries_kind
            node_id=libraries_id
            map_node=map_node
        />
        <h2 class="content-social-heading">{move || tr("content.social_activity")}</h2>
        <RelatedPostsSection node_kind=posts_kind node_id=posts_id />
        <ContributionsSection node_kind=contributions_kind node_id=contributions_id />
        <LiveSection node_kind=live_kind node_id=live_id can_create=can_broadcast />
        <DebatesSection node_kind=debates_kind node_id=debates_id can_create=can_debate />
        <Show when=move || !is_folder fallback=|| view! { <></> }>
            <section class="content-section" data-testid="content-comments">
                <CommentsPanel file_id=comments_id.clone() />
            </section>
            <section class="content-section" data-testid="content-activity">
                <div class="content-section-header">
                    <h2>{move || tr("content.audit_timeline")}</h2>
                </div>
                <p class="hint">{move || tr("content.audit_hint")}</p>
                <ActivityTimeline file_id=Some(activity_id.clone()) />
            </section>
        </Show>
    }
}

/// "In Libraries" (§2.7): libraries referencing this node that
/// the caller may see, cursor-paginated, plus the relationship
/// map (content ↔ owner ↔ libraries) built from the same data.
#[component]
fn InLibrariesSection(node_kind: String, node_id: String, map_node: FileItem) -> impl IntoView {
    let items: RwSignal<Vec<LibrarySummaryItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let load_kind = node_kind.clone();
    let load_id = node_id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let kind = load_kind.clone();
        let id = load_id.clone();
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_node_libraries(&kind, &id, token.as_deref()).await {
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
    let map_node = StoredValue::new(map_node);
    view! {
        <section class="content-section" data-testid="content-in-libraries">
            <div class="content-section-header">
                <h2>{move || tr("content.in_libraries")}</h2>
            </div>
            <Show when=move || loading.get() && items.get().is_empty() fallback=|| view! { <></> }>
                <LoadingState />
            </Show>
            {move || {
                error.get().map(|err| {
                    view! {
                        <ErrorState
                            error=err
                            on_retry=Callback::new(move |()| load.run(false))
                        />
                    }
                })
            }}
            <Show
                when=move || !loading.get() && error.get().is_none() && items.get().is_empty()
                fallback=|| view! { <></> }
            >
                <EmptyState message_key="content.in_libraries_empty" icon="library" />
            </Show>
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    {
                        let members = item.member_count.to_string();
                        let followers = item.follower_count.to_string();
                        view! {
                            <article class="feed-card" data-testid="content-library">
                                {item.cover_url.clone().map(|url| view! {
                                    <img class="search-hit-cover" src=url alt="" loading="lazy" />
                                })}
                                <p class="feed-card-title">
                                    <Icon kind="library" />
                                    <a href=format!("/libraries/{}", crate::api::url_encode(&item.id)) dir="auto">
                                        {item.name.clone()}
                                    </a>
                                </p>
                                {(!item.description.is_empty()).then(|| view! {
                                    <p dir="auto">{item.description.clone()}</p>
                                })}
                                <p class="feed-meta">
                                    {move || {
                                        tr_params(
                                            "libraries.members_count",
                                            &[("count", members.as_str())],
                                        )
                                    }}
                                    {" · "}
                                    {move || {
                                        tr_params(
                                            "social.followers_count",
                                            &[("count", followers.as_str())],
                                        )
                                    }}
                                </p>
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
                test_id="content-libraries-load-more"
            />
            {move || {
                let node = map_node.get_value();
                let mut nodes = vec![MapNode {
                    id: node.id.clone(),
                    kind: "content".to_string(),
                    label: node.name.clone(),
                    href: Some(format!("/content/{}", node.id)),
                }];
                if !node.owner_id.is_empty() {
                    nodes.push(MapNode {
                        id: node.owner_id.clone(),
                        kind: "person".to_string(),
                        label: if node.owner_name.is_empty() {
                            tr("content.owner")
                        } else {
                            node.owner_name.clone()
                        },
                        href: Some(format!("/users/{}", node.owner_id)),
                    });
                }
                for library in items.get() {
                    nodes.push(MapNode {
                        id: library.id.clone(),
                        kind: "library".to_string(),
                        label: library.name.clone(),
                        href: Some(format!("/libraries/{}", library.id)),
                    });
                }
                view! { <RelationshipMap nodes=nodes title_key="map.content_title" /> }
            }}
        </section>
    }
}

/// Preview area: media renders inline through the existing
/// content endpoint (read access only — download stays a
/// separate capability), documents reuse `DocumentPreview`,
/// everything else gets an honest type placeholder.
#[component]
fn ContentPreview(node: FileItem) -> impl IntoView {
    let name = node.name.clone();
    if node.is_folder() {
        return view! {
            <div class="content-preview content-preview-placeholder" data-testid="content-preview">
                <Icon kind="folder" />
            </div>
        }
        .into_any();
    }
    if node.is_image() {
        let src = node.lightbox_url();
        let failed: RwSignal<bool> = RwSignal::new(false);
        return view! {
            <div class="content-preview" data-testid="content-preview">
                <Show when=move || !failed.get() fallback=move || view! {
                    <div class="content-preview-placeholder">
                        <Icon kind="image" />
                    </div>
                }>
                    <img
                        class="content-preview-image"
                        src=src.clone()
                        alt=name.clone()
                        on:error=move |_| failed.set(true)
                    />
                </Show>
            </div>
        }
        .into_any();
    }
    if node.is_video() {
        let src = node.content_url("original");
        return view! {
            <div class="content-preview" data-testid="content-preview">
                <video class="content-preview-media" controls preload="metadata" src=src></video>
            </div>
        }
        .into_any();
    }
    if node.is_audio() {
        let src = node.content_url("original");
        return view! {
            <div class="content-preview" data-testid="content-preview">
                <audio class="content-preview-audio" controls preload="metadata" src=src></audio>
            </div>
        }
        .into_any();
    }
    view! {
        <div class="content-preview" data-testid="content-preview">
            <DocumentPreview file=node />
        </div>
    }
    .into_any()
}

/// Favorite toggle gated on the reported capability, with
/// pending/error states (§7).
#[component]
fn FavoriteToggle(node: FileItem) -> impl IntoView {
    let favorite: RwSignal<bool> = RwSignal::new(node.is_favorite);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let node_id = node.id.clone();
    let is_folder = node.is_folder();
    view! {
        <span class="content-action-wrap">
            <button
                type="button"
                class="btn btn-small"
                data-testid="content-favorite-toggle"
                aria-pressed=move || favorite.get().to_string()
                disabled=move || pending.get()
                on:click=move |_| {
                    if pending.get() {
                        return;
                    }
                    pending.set(true);
                    error.set(None);
                    let was_favorite = favorite.get();
                    let id = node_id.clone();
                    spawn_local(async move {
                        let result = match (is_folder, was_favorite) {
                            (true, true) => remove_favorite_folder(&id).await,
                            (true, false) => add_favorite_folder(&id).await,
                            (false, true) => remove_favorite(&id).await,
                            (false, false) => add_favorite(&id).await,
                        };
                        match result {
                            Ok(()) => favorite.set(!was_favorite),
                            Err(err) => error.set(Some(err)),
                        }
                        pending.set(false);
                    });
                }
            >
                <Icon kind="star" />
                {" "}
                {move || tr(if favorite.get() {
                    "files.favorite_remove"
                } else {
                    "files.favorite_add"
                })}
            </button>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <span class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </span>
            </Show>
        </span>
    }
}

/// Follow-file action, seeded from the node DTO's follow state
/// (Wave 1) with the follower count. Following never grants
/// read access — the hint says so plainly.
#[component]
fn FollowFileAction(
    file_id: String,
    initial_following: bool,
    follower_count: i64,
) -> impl IntoView {
    let count: RwSignal<i64> = RwSignal::new(follower_count);
    view! {
        <span class="content-action-wrap" data-testid="content-follow">
            <FollowButton
                target_kind="file"
                target_id=file_id
                initial_following=initial_following
                test_id="content-follow-toggle"
                primary=true
                on_changed=Callback::new(move |following: bool| {
                    count.update(|value| {
                        *value = if following {
                            value.saturating_add(1)
                        } else {
                            value.saturating_sub(1).max(0)
                        }
                    })
                })
            />
            <span class="feed-meta" data-testid="content-follower-count">
                {move || {
                    let value = count.get().to_string();
                    crate::i18n::tr_params(
                        "social.followers_count",
                        &[("count", value.as_str())],
                    )
                }}
            </span>
            <span class="hint">{move || tr("content.follow_hint")}</span>
        </span>
    }
}

/// Header card: preview, name, type/size/sharing meta, and the
/// actions the reported capabilities allow.
#[component]
fn ContentHeader(node: FileItem) -> impl IntoView {
    // Reactive: the session may resolve after the node loads, so
    // ownership must not be sampled once at mount.
    let session = use_session();
    let owner_id = node.owner_id.clone();
    let is_owner = Signal::derive(move || session.get().is_some_and(|user| user.id == owner_id));
    let is_folder = node.is_folder();
    let badge = if is_folder {
        None
    } else {
        Some(file_type_badge(&node.name))
    };
    let icon = if is_folder {
        "folder"
    } else {
        match node.category.as_deref() {
            Some("image") => "image",
            Some("audio") => "audio",
            Some("video") => "video",
            _ => file_icon_kind(&node.name),
        }
    };
    let sharing_mode = node.sharing_mode.clone();
    let size = if is_folder {
        None
    } else {
        Some(format_size(node.size_bytes))
    };
    let can_download = node.capabilities.can_download;
    let can_print = node.capabilities.can_print;
    let can_favorite = node.capabilities.can_favorite;
    let download_href = node.download_url("original");
    let print_href = node.print_url();
    let initial_following = node.is_following;
    let follower_count = node.follower_count;
    let resolved = use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let folder_href = format!("/folders/{}", crate::api::url_encode(&node.id));
    let files_href = format!("/files?select={}", crate::api::url_encode(&node.id));
    let preview_node = StoredValue::new(node.clone());
    let favorite_node = StoredValue::new(node.clone());
    let follow_id = node.id.clone();
    let report_kind = if is_folder { "folder" } else { "file" }.to_string();
    let report_id = node.id.clone();
    view! {
        <article class="feed-card content-header" data-testid="content-header">
            <ContentPreview node=preview_node.get_value() />
            <div class="content-header-main">
                <h1 dir="auto">{node.name.clone()}</h1>
                <p class="feed-meta">
                    <span class="attachment-badge" aria-hidden="true">
                        <Icon kind=icon />
                        {badge.map(|badge| view! { <span>{badge}</span> })}
                    </span>
                    {" "}
                    <span data-testid="content-sharing-mode">
                        {move || sharing_mode_label(&sharing_mode)}
                    </span>
                    {size.map(|size| view! { {" · "} {size} })}
                </p>
                <div class="feed-card-actions">
                    <Show when=move || !is_folder fallback=|| view! { <></> }>
                        <FollowFileAction
                            file_id=follow_id.clone()
                            initial_following=initial_following
                            follower_count=follower_count
                        />
                    </Show>
                    <span class="feed-kind-chip" data-testid="content-can-read">
                        {move || tr("content.capability.read")}
                    </span>
                    <Show when=move || can_print fallback=|| view! { <></> }>
                        <a
                            class="btn btn-small"
                            data-testid="content-print"
                            href=print_href.clone()
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            {move || tr("content.capability.print")}
                        </a>
                    </Show>
                    <Show when=move || can_download fallback=|| view! { <></> }>
                        <a
                            class="btn btn-small"
                            data-testid="content-download"
                            href=download_href.clone()
                            download
                        >
                            <Icon kind="download" />
                            {" "}
                            {move || tr("files.download")}
                        </a>
                    </Show>
                    <Show
                        when=move || can_favorite && !anonymous.get()
                        fallback=|| view! { <></> }
                    >
                        <FavoriteToggle node=favorite_node.get_value() />
                    </Show>
                    {move || {
                        if is_folder {
                            Some(view! {
                                <a class="btn btn-small" data-testid="content-open-location" href=folder_href.clone()>
                                    {move || tr("content.open_folder")}
                                </a>
                            }.into_any())
                        } else if is_owner.get() {
                            Some(view! {
                                <a class="btn btn-small" data-testid="content-open-location" href=files_href.clone()>
                                    {move || tr("content.open_in_files")}
                                </a>
                            }.into_any())
                        } else {
                            None
                        }
                    }}
                    <Show when=move || !is_owner.get() fallback=|| view! { <></> }>
                        <ReportButton target_kind=report_kind.clone() target_id=report_id.clone() />
                    </Show>
                </div>
            </div>
        </article>
    }
}

/// Owner identity from the node DTO (Wave 1 owner fields);
/// no extra request, never a guessed name.
#[component]
fn OwnerIdentity(
    owner_id: String,
    owner_name: String,
    owner_avatar_url: Option<String>,
    #[prop(optional)] test_id: Option<&'static str>,
) -> impl IntoView {
    if owner_id.is_empty() {
        return view! {
            <span class="hint">{move || tr("content.owner_unknown")}</span>
        }
        .into_any();
    }
    let name = if owner_name.is_empty() {
        tr("content.owner")
    } else {
        owner_name
    };
    view! {
        <span data-testid=test_id>
            {match owner_avatar_url {
                Some(url) => view! {
                    <PersonIdentity user_id=owner_id name=name avatar_url=url />
                }
                .into_any(),
                None => view! {
                    <PersonIdentity user_id=owner_id name=name />
                }
                .into_any(),
            }}
        </span>
    }
    .into_any()
}

/// About card: owner, sharing mode, reported capabilities,
/// rights/attribution declaration, and the shared details grid.
#[component]
fn ContentAbout(node: FileItem) -> impl IntoView {
    let session = use_session();
    let sharing_mode = node.sharing_mode.clone();
    let capability_list = capability_keys(&node.capabilities);
    let can_download = node.capabilities.can_download;
    // Reactive for the same reason as the header: the session
    // may resolve after the node loads.
    let rights_owner_id = node.owner_id.clone();
    let editable_rights = Signal::derive(move || {
        session.get().is_some_and(|user| {
            user.id == rights_owner_id || user.role.eq_ignore_ascii_case("admin")
        })
    });
    let node_kind = if node.is_folder() { "folder" } else { "file" }.to_string();
    let details_node = StoredValue::new(node.clone());
    view! {
        <section class="content-section feed-card" data-testid="content-about">
            <div class="content-section-header">
                <h2>{move || tr("content.about")}</h2>
            </div>
            <dl class="inspector-grid">
                <div>
                    <dt>{move || tr("content.owner")}</dt>
                    <dd>
                            <OwnerIdentity
                                test_id="content-owner"
                                owner_id=node.owner_id.clone()
                                owner_name=node.owner_name.clone()
                                owner_avatar_url=node.owner_avatar_url.clone()
                            />
                        </dd>
                </div>
                <div>
                    <dt>{move || tr("content.sharing_mode")}</dt>
                    <dd>{move || sharing_mode_label(&sharing_mode)}</dd>
                </div>
                <div>
                    <dt>{move || tr("content.uploader")}</dt>
                    <dd>
                        <OwnerIdentity
                            owner_id=node.owner_id.clone()
                            owner_name=node.owner_name.clone()
                            owner_avatar_url=node.owner_avatar_url.clone()
                        />
                        <p class="hint">{move || tr("content.attribution_hint")}</p>
                    </dd>
                </div>
                {node.mime_type.clone().map(|mime| view! {
                    <div>
                        <dt>{move || tr("content.file_type")}</dt>
                        <dd dir="auto">{mime}</dd>
                    </div>
                })}
                {node.page_count.filter(|count| *count > 0).map(|count| {
                    let count = count.to_string();
                    view! {
                        <div>
                            <dt>{move || tr("content.pages")}</dt>
                            <dd>
                                {move || {
                                    crate::i18n::tr_params(
                                        "content.page_count",
                                        &[("count", count.as_str())],
                                    )
                                }}
                            </dd>
                        </div>
                    }
                })}
                <div class="inspector-wide">
                    <dt>{move || tr("content.capabilities")}</dt>
                    <dd>
                        <ul class="content-capabilities" data-testid="content-capabilities">
                            <For
                                each=move || capability_list.clone()
                                key=|key| *key
                                let:key
                            >
                                <li class="feed-kind-chip">{move || tr(key)}</li>
                            </For>
                        </ul>
                        <Show when=move || !can_download fallback=|| view! { <></> }>
                            <p class="hint" data-testid="content-download-unavailable">
                                {move || tr("content.download_unavailable")}
                            </p>
                        </Show>
                    </dd>
                </div>
            </dl>
            {move || view! {
                <RightsSection
                    node_kind=node_kind.clone()
                    node_id=node.id.clone()
                    editable=editable_rights.get()
                />
            }}
            <NodeDetailsGrid file=details_node.get_value() />
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_keys_report_exactly_the_server_flags() {
        let reader = Capabilities {
            can_comment: true,
            can_favorite: true,
            ..Default::default()
        };
        assert_eq!(
            capability_keys(&reader),
            vec![
                "content.capability.read",
                "content.capability.comment",
                "content.capability.favorite",
            ]
        );
        let owner = Capabilities {
            can_download: true,
            can_rename: true,
            can_move: true,
            can_delete: true,
            can_share: true,
            can_favorite: true,
            can_restore: false,
            can_comment: true,
            can_broadcast: true,
            can_debate: true,
            can_print: true,
        };
        let keys = capability_keys(&owner);
        assert!(keys.contains(&"content.capability.download"));
        assert!(keys.contains(&"content.capability.broadcast"));
        assert!(keys.contains(&"content.capability.debate"));
        assert!(keys.contains(&"content.capability.print"));
        assert!(keys.contains(&"content.capability.share"));
        assert!(!keys.contains(&"content.capability.restore"));
    }
}
