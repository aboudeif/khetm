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
//! Backend gaps are documented in
//! `docs/implementation/ui-4-content.md` (no libraries-referencing
//! endpoint, related posts match association only, no owner name
//! on the node DTO, folder comments/activity are file-only).

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, Capabilities, FileItem, PublicProfileItem, add_favorite, add_favorite_folder,
    get_file, get_public_profile, list_my_following, remove_favorite, remove_favorite_folder,
    use_session,
};
use crate::components::activity::ActivityTimeline;
use crate::components::comments::CommentsPanel;
use crate::components::content_social::{
    ContributionsSection, DebatesSection, LiveSection, RelatedPostsSection,
};
use crate::components::dialogs::{DocumentPreview, NodeDetailsGrid};
use crate::components::icons::Icon;
use crate::components::share_dialog::RightsSection;
use crate::components::social::{
    FollowButton, PersonIdentity, ReportButton, file_icon_kind, file_type_badge, sharing_mode_label,
};
use crate::format::format_size;
use crate::i18n::tr;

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
    view! {
        <ContentHeader node=header_node.get_value() />
        <ContentAbout node=about_node.get_value() />
        <RelatedPostsSection node_kind=posts_kind node_id=posts_id />
        <ContributionsSection node_kind=contributions_kind node_id=contributions_id />
        <LiveSection node_kind=live_kind node_id=live_id />
        <DebatesSection node_kind=debates_kind node_id=debates_id />
        <Show when=move || !is_folder fallback=|| view! { <></> }>
            <section class="content-section" data-testid="content-comments">
                <CommentsPanel file_id=comments_id.clone() />
            </section>
            <section class="content-section" data-testid="content-activity">
                <div class="content-section-header">
                    <h2>{move || tr("content.activity")}</h2>
                </div>
                <ActivityTimeline file_id=Some(activity_id.clone()) />
            </section>
        </Show>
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

/// Follow-file action. The node DTO carries no follow state, so
/// it is seeded from `GET /me/following?kind=file` (UI-3 pattern)
/// before the shared `FollowButton` mounts.
#[component]
fn FollowFileAction(file_id: String) -> impl IntoView {
    let seeded: RwSignal<Option<bool>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let seed_id = file_id.clone();
    let seed: Callback<()> = Callback::new(move |()| {
        let id = seed_id.clone();
        error.set(None);
        spawn_local(async move {
            match list_my_following(Some("file")).await {
                Ok(found) => {
                    seeded.set(Some(found.iter().any(|target| target.target_id == id)));
                }
                Err(err) => error.set(Some(err)),
            }
        });
    });
    seed.run(());
    view! {
        <span class="content-action-wrap" data-testid="content-follow">
            <Show when=move || seeded.get().is_none() && error.get().is_none() fallback=|| view! { <></> }>
                <span class="hint" role="status">{move || tr("common.loading")}</span>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <span class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </span>
                <button type="button" class="btn btn-small" on:click=move |_| seed.run(())>
                    {move || tr("common.retry")}
                </button>
            </Show>
            {move || seeded.get().map(|following| view! {
                <FollowButton
                    target_kind="file"
                    target_id=file_id.clone()
                    initial_following=following
                    test_id="content-follow-toggle"
                    primary=true
                />
            })}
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
    let can_favorite = node.capabilities.can_favorite;
    let download_href = node.download_url("original");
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
                        <FollowFileAction file_id=follow_id.clone() />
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
                    <Show when=move || can_favorite fallback=|| view! { <></> }>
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

/// Owner identity from the public profile endpoint (the node DTO
/// carries only `owner_id`). Failure shows a localized error
/// with retry — never a guessed name.
#[component]
fn OwnerIdentity(owner_id: String) -> impl IntoView {
    let profile: RwSignal<Option<PublicProfileItem>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let load_id = owner_id.clone();
    let load: Callback<()> = Callback::new(move |()| {
        let id = load_id.clone();
        error.set(None);
        spawn_local(async move {
            match get_public_profile(&id).await {
                Ok(found) => profile.set(Some(found)),
                Err(err) => error.set(Some(err)),
            }
        });
    });
    if owner_id.is_empty() {
        return view! {
            <span class="hint">{move || tr("content.owner_unknown")}</span>
        }
        .into_any();
    }
    load.run(());
    view! {
        <span data-testid="content-owner">
            <Show when=move || profile.get().is_none() && error.get().is_none() fallback=|| view! { <></> }>
                <span class="hint" role="status">{move || tr("common.loading")}</span>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <span class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </span>
                <button type="button" class="btn btn-small" on:click=move |_| load.run(())>
                    {move || tr("common.retry")}
                </button>
            </Show>
            {move || {
                profile.get().map(|owner| match owner.avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=owner.id.clone()
                            name=owner.display_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=owner.id.clone()
                            name=owner.display_name.clone()
                        />
                    }
                    .into_any(),
                })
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
                    <dd><OwnerIdentity owner_id=node.owner_id.clone() /></dd>
                </div>
                <div>
                    <dt>{move || tr("content.sharing_mode")}</dt>
                    <dd>{move || sharing_mode_label(&sharing_mode)}</dd>
                </div>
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
        assert!(keys.contains(&"content.capability.share"));
        assert!(!keys.contains(&"content.capability.restore"));
    }
}
