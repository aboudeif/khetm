//! Libraries pages (`/libraries`, `/libraries/:id`) and the public
//! profile page (`/users/:id`) — Stage 2 social surfaces.
//!
//! Minimal by design: list/create/join/leave/follow libraries, view
//! a library's sections and readable content, view a profile and
//! follow its owner. Authorization is the server's; these pages
//! only render what the API returns.

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionItem, FollowTargetItem, InvitationItem, JoinRequestItem,
    LibraryContentItem, LibraryItem, LibraryMemberItem, LibrarySectionItem, PublicProfileItem,
    block_user, create_library, decide_join_request, fetch_contributions, follow_target,
    get_library, get_public_profile, invite_member, join_library, leave_library, list_followers,
    list_join_requests, list_libraries, list_library_content, list_library_members,
    list_library_sections, list_my_following, lookup_user_by_email, my_invitations,
    request_join_library, respond_invitation, transfer_ownership, unfollow_target,
    upload_library_cover,
};
use crate::components::icons::Icon;
use crate::components::social::{ReportButton, sharing_mode_label};
use crate::i18n::{tr, tr_params};
use crate::pages::feed::{PostComposer, WallList};

/// One library-list mutation, run through the shared
/// pending/error/refresh path.
#[derive(Clone)]
enum LibraryAction {
    Join,
    Leave,
    Request,
    Respond(bool),
}

#[component]
pub fn LibrariesPage() -> impl IntoView {
    let libraries: RwSignal<Vec<LibraryItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let new_name: RwSignal<String> = RwSignal::new(String::new());
    let new_description: RwSignal<String> = RwSignal::new(String::new());
    let invitations: RwSignal<Vec<InvitationItem>> = RwSignal::new(Vec::new());
    // UI-2 interaction quality: every mutation is single-flight
    // (pending), failures surface in `error`, and follow state is
    // tracked locally after a confirmed action because the
    // library list DTO carries no `is_following` (documented gap).
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let followed: RwSignal<Vec<String>> = RwSignal::new(Vec::new());

    let load: Callback<()> = Callback::new(move |()| {
        loading.set(true);
        spawn_local(async move {
            match list_libraries().await {
                Ok(items) => {
                    error.set(None);
                    libraries.set(items);
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(());
    let load_invitations: Callback<()> = Callback::new(move |()| {
        spawn_local(async move {
            match my_invitations().await {
                Ok(items) => invitations.set(items),
                Err(err) => error.set(Some(err)),
            }
        });
    });
    load_invitations.run(());

    let create_click = move |_| {
        let name = new_name.get();
        let description = new_description.get();
        if name.trim().is_empty() || pending.get().is_some() {
            return;
        }
        pending.set(Some("create".to_string()));
        error.set(None);
        spawn_local(async move {
            match create_library(name.trim(), description.trim()).await {
                Ok(_) => {
                    new_name.set(String::new());
                    new_description.set(String::new());
                    load.run(());
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };

    // Shared runner for join/leave/request/respond: pending guard,
    // localized error on failure, list refresh on success.
    let act: Callback<(String, LibraryAction)> =
        Callback::new(move |(id, action): (String, LibraryAction)| {
            if pending.get().is_some() {
                return;
            }
            pending.set(Some(id.clone()));
            error.set(None);
            notice.set(None);
            spawn_local(async move {
                let result = match &action {
                    LibraryAction::Join => join_library(&id).await.map(|_| ()),
                    LibraryAction::Leave => leave_library(&id).await,
                    LibraryAction::Request => request_join_library(&id, "").await.map(|_| ()),
                    LibraryAction::Respond(accept) => respond_invitation(&id, *accept).await,
                };
                match result {
                    Ok(()) => {
                        if matches!(action, LibraryAction::Request) {
                            notice.set(Some(tr("libraries.request_sent")));
                        }
                        if matches!(action, LibraryAction::Respond(_)) {
                            load_invitations.run(());
                        }
                        load.run(());
                    }
                    Err(err) => error.set(Some(err)),
                }
                pending.set(None);
            });
        });
    let join_click = Callback::new(move |id: String| act.run((id, LibraryAction::Join)));
    let leave_click = Callback::new(move |id: String| act.run((id, LibraryAction::Leave)));
    let request_click = Callback::new(move |id: String| act.run((id, LibraryAction::Request)));
    let respond_click = Callback::new(move |(id, accept): (String, bool)| {
        act.run((id, LibraryAction::Respond(accept)))
    });
    let follow_click = Callback::new(move |id: String| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some(id.clone()));
        error.set(None);
        let was_following = followed.get().contains(&id);
        spawn_local(async move {
            let result = if was_following {
                unfollow_target("library", &id).await
            } else {
                follow_target("library", &id).await
            };
            match result {
                Ok(()) => followed.update(|ids| {
                    if was_following {
                        ids.retain(|candidate| candidate != &id);
                    } else {
                        ids.push(id.clone());
                    }
                }),
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });

    view! {
        <section class="libraries-page" data-testid="libraries-page">
            <div class="page-header-row">
                <div class="page-header-title">
                    <span class="page-title-icon" aria-hidden="true">
                        <Icon kind="library" />
                    </span>
                    <div>
                        <h1>{move || tr("libraries.title")}</h1>
                        <p class="page-subtitle">{move || tr("libraries.subtitle")}</p>
                    </div>
                </div>
            </div>

            <Show when=move || !invitations.get().is_empty() fallback=|| view! { <></> }>
                <div class="feed-card" data-testid="library-invitations">
                    <h2>{move || tr("libraries.invitations")}</h2>
                    <For each=move || invitations.get() key=|i| i.id.clone() let:invitation>
                        {
                            let accept_id = StoredValue::new(invitation.id.clone());
                            let decline_id = StoredValue::new(invitation.id.clone());
                            let library_name = invitation.library_name.clone();
                            view! {
                                <div class="feed-rail-row">
                                    <span dir="auto">
                                        {tr_params(
                                            "libraries.invited_to",
                                            &[("library", library_name.as_str())],
                                        )}
                                    </span>
                                    <button
                                        type="button"
                                        class="btn btn-primary btn-small"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            respond_click.run((accept_id.get_value(), true))
                                        }
                                    >
                                        {move || tr("libraries.accept")}
                                    </button>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            respond_click.run((decline_id.get_value(), false))
                                        }
                                    >
                                        {move || tr("libraries.decline")}
                                    </button>
                                </div>
                            }
                        }
                    </For>
                </div>
            </Show>

            <div class="library-create">
                <input
                    type="text"
                    data-testid="library-new-name"
                    placeholder=move || tr("libraries.name_placeholder")
                    prop:value=move || new_name.get()
                    on:input=move |ev| new_name.set(event_target_value(&ev))
                />
                <input
                    type="text"
                    data-testid="library-new-description"
                    placeholder=move || tr("libraries.description_placeholder")
                    prop:value=move || new_description.get()
                    on:input=move |ev| new_description.set(event_target_value(&ev))
                />
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="library-create"
                    disabled=move || pending.get().is_some()
                    on:click=create_click
                >
                    {move || tr("libraries.create")}
                </button>
            </div>

            <Show when=move || notice.get().is_some() fallback=|| view! { <></> }>
                <p class="success" role="status">
                    {move || notice.get().unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || loading.get() && libraries.get().is_empty() fallback=|| view! { <></> }>
                <p class="hint">{move || tr("common.loading")}</p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || !loading.get() && libraries.get().is_empty() fallback=|| view! { <></> }>
                <div class="empty-state-card">
                    <Icon kind="library" />
                    <p>{move || tr("libraries.empty")}</p>
                </div>
            </Show>

            <div class="library-grid">
                <For each=move || libraries.get() key=|library| library.id.clone() let:library>
                    {move || {
                        let href = format!("/libraries/{}", library.id);
                        // StoredValue is Copy, so the For/Show
                        // closures stay Fn while handlers own ids.
                        let join_id = StoredValue::new(library.id.clone());
                        let leave_id = StoredValue::new(library.id.clone());
                        let follow_id = StoredValue::new(library.id.clone());
                        let is_member = library.is_member;
                        let is_owner = library.is_owner;
                        let policy = library.membership_policy.clone();
                        let request_pending =
                            library.join_request_status.as_deref() == Some("pending");
                        let cover_url = library.cover_url.clone();
                        let members = tr_params(
                            "libraries.members_count",
                            &[("count", &library.member_count.to_string())],
                        );
                        let content = tr_params(
                            "libraries.content_count",
                            &[("count", &library.content_count.to_string())],
                        );
                        view! {
                            <article class="library-card">
                                {cover_url.map(|url| view! {
                                    <img class="library-cover" src=url alt="" />
                                })}
                                <h2 dir="auto">
                                    <a href=href>{library.name.clone()}</a>
                                </h2>
                                <p dir="auto">{library.description.clone()}</p>
                                <p class="library-meta">{members}" · "{content}</p>
                                <div class="row-actions">
                                    <Show
                                        when=move || !is_member
                                        fallback=move || {
                                            view! {
                                                <Show when=move || !is_owner fallback=|| view! { <></> }>
                                                    <button
                                                        type="button"
                                                        class="btn"
                                                        disabled=move || pending.get().is_some()
                                                        on:click=move |_| leave_click.run(leave_id.get_value())
                                                    >
                                                        {move || tr("libraries.leave")}
                                                    </button>
                                                </Show>
                                            }
                                        }
                                    >
                                        {match policy.as_str() {
                                            "approval" => view! {
                                                <button
                                                    type="button"
                                                    class="btn btn-primary"
                                                    disabled=move || {
                                                        request_pending || pending.get().is_some()
                                                    }
                                                    on:click=move |_| {
                                                        request_click.run(join_id.get_value())
                                                    }
                                                >
                                                    {move || {
                                                        tr(if request_pending {
                                                            "libraries.request_pending"
                                                        } else {
                                                            "libraries.request_join"
                                                        })
                                                    }}
                                                </button>
                                            }
                                                .into_any(),
                                            "invitation" => view! {
                                                <button type="button" class="btn" disabled=true>
                                                    {move || tr("libraries.invitation_only")}
                                                </button>
                                            }
                                                .into_any(),
                                            _ => view! {
                                                <button
                                                    type="button"
                                                    class="btn btn-primary"
                                                    disabled=move || pending.get().is_some()
                                                    on:click=move |_| {
                                                        join_click.run(join_id.get_value())
                                                    }
                                                >
                                                    {move || tr("libraries.join")}
                                                </button>
                                            }
                                                .into_any(),
                                        }}
                                    </Show>
                                    <button
                                        type="button"
                                        class="btn"
                                        data-testid="library-follow-toggle"
                                        aria-pressed=move || {
                                            followed
                                                .get()
                                                .contains(&follow_id.get_value())
                                                .to_string()
                                        }
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| follow_click.run(follow_id.get_value())
                                    >
                                        {move || {
                                            tr(if followed.get().contains(&follow_id.get_value()) {
                                                "social.unfollow"
                                            } else {
                                                "social.follow"
                                            })
                                        }}
                                    </button>
                                </div>
                            </article>
                        }
                    }}
                </For>
            </div>
        </section>
    }
}

#[component]
pub fn LibraryPage() -> impl IntoView {
    let params = use_params_map();
    let library_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let library: RwSignal<Option<LibraryItem>> = RwSignal::new(None);
    let sections: RwSignal<Vec<LibrarySectionItem>> = RwSignal::new(Vec::new());
    let content: RwSignal<Vec<LibraryContentItem>> = RwSignal::new(Vec::new());
    let contributions: RwSignal<Vec<ContributionItem>> = RwSignal::new(Vec::new());
    let wall_reload: RwSignal<u64> = RwSignal::new(0);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    Effect::new(move |_| {
        if let Some(id) = library_id.get() {
            spawn_local(async move {
                match get_library(&id).await {
                    Ok(item) => {
                        error.set(None);
                        library.set(Some(item));
                    }
                    Err(err) => error.set(Some(err)),
                }
                match list_library_sections(&id).await {
                    Ok(items) => sections.set(items),
                    Err(err) => error.set(Some(err)),
                }
                match list_library_content(&id).await {
                    Ok(items) => content.set(items),
                    Err(err) => error.set(Some(err)),
                }
                match fetch_contributions("library", &id).await {
                    Ok(items) => contributions.set(items),
                    Err(err) => error.set(Some(err)),
                }
            });
        }
    });

    view! {
        <section class="library-page" data-testid="library-page">
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            {move || {
                library.get().map(|library| {
                    let members = tr_params(
                        "libraries.members_count",
                        &[("count", &library.member_count.to_string())],
                    );
                    let cover_url = library.cover_url.clone();
                    view! {
                        {cover_url.map(|url| view! {
                            <img class="library-cover library-cover-large" src=url alt="" />
                        })}
                        <div class="page-header-row">
                            <div class="page-header-title">
                                <span class="page-title-icon" aria-hidden="true">
                                    <Icon kind="library" />
                                </span>
                                <div>
                                    <h1 dir="auto">{library.name.clone()}</h1>
                                    <p class="page-subtitle" dir="auto">
                                        {library.description.clone()}
                                    </p>
                                    <p class="library-meta">{members}</p>
                                    <ReportButton
                                        target_kind="library".to_string()
                                        target_id=library.id.clone()
                                    />
                                </div>
                            </div>
                        </div>
                    }
                })
            }}

            <Show when=move || !sections.get().is_empty() fallback=|| view! { <></> }>
                <h2>{move || tr("libraries.sections")}</h2>
                <ul class="library-sections">
                    <For each=move || sections.get() key=|section| section.id.clone() let:section>
                        <li dir="auto">
                            {section.name.clone()}
                            {" ("}
                            {section.content_count}
                            {")"}
                        </li>
                    </For>
                </ul>
            </Show>

            <h2>{move || tr("libraries.content")}</h2>
            <Show when=move || content.get().is_empty() fallback=|| view! { <></> }>
                <div class="empty-state-card">
                    <Icon kind="library" />
                    <p>{move || tr("libraries.content_empty")}</p>
                </div>
            </Show>
            <div class="table-scroll">
                <table class="file-list">
                    <tbody>
                        <For each=move || content.get() key=|item| item.id.clone() let:item>
                            <tr>
                                <td>
                                    <div class="row-name-cell">
                                        <Icon kind=if item.node_kind == "folder" {
                                            "folder"
                                        } else {
                                            "file"
                                        } />
                                        <span dir="auto">{item.node_name.clone()}</span>
                                    </div>
                                </td>
                                <td>
                                    {
                                        let mode = item.sharing_mode.clone();
                                        move || sharing_mode_label(&mode)
                                    }
                                </td>
                            </tr>
                        </For>
                    </tbody>
                </table>
            </div>

            {move || {
                library.get().map(|item| {
                    let wall_path = format!("libraries/{}/wall", item.id);
                    let is_member = item.is_member;
                    let library_id = item.id.clone();
                    view! {
                        <h2>{move || tr("post.wall")}</h2>
                        <Show when=move || is_member fallback=|| view! { <></> }>
                            <PostComposer
                                node_kind="library".to_string()
                                node_id=library_id.clone()
                                on_published=Callback::new(move |()| {
                                    wall_reload.update(|n| *n += 1)
                                })
                            />
                        </Show>
                        <WallList path=wall_path reload_key=wall_reload />
                        <LibraryManage library=item />
                    }
                })
            }}

            <h2>{move || tr("libraries.contributions")}</h2>
            <Show when=move || contributions.get().is_empty() fallback=|| view! { <></> }>
                <p class="hint">{move || tr("libraries.contributions_empty")}</p>
            </Show>
            <div class="feed-list">
                <For
                    each=move || contributions.get()
                    key=|item| item.id.clone()
                    let:item
                >
                    {
                        let author = item.author_name.clone();
                        view! {
                            <article class="feed-card" data-testid="contribution-card">
                                <p class="feed-card-line">
                                    <span class="contribution-chip">
                                        {tr("feed.contribution_chip")}
                                    </span>
                                    <strong dir="auto">{item.title.clone()}</strong>
                                </p>
                                <p class="feed-meta" dir="auto">{item.body.clone()}</p>
                                <p class="feed-meta">
                                    {tr_params(
                                        "feed.contribution_by",
                                        &[("author", author.as_str())],
                                    )}
                                    {(!item.original_author.is_empty()).then(|| {
                                        view! {
                                            {" · "}
                                            <span dir="auto">
                                                {item.original_author.clone()}
                                            </span>
                                        }
                                    })}
                                </p>
                            </article>
                        }
                    }
                </For>
            </div>
        </section>
    }
}

#[component]
pub fn ProfilePage() -> impl IntoView {
    let params = use_params_map();
    let user_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let profile: RwSignal<Option<PublicProfileItem>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);

    let load: Callback<String> = Callback::new(move |id: String| {
        spawn_local(async move {
            match get_public_profile(&id).await {
                Ok(item) => {
                    error.set(None);
                    profile.set(Some(item));
                }
                Err(err) => error.set(Some(err)),
            }
        });
    });

    Effect::new(move |_| {
        if let Some(id) = user_id.get() {
            load.run(id);
        }
    });

    let blocked: RwSignal<bool> = RwSignal::new(false);
    let profile_pending: RwSignal<bool> = RwSignal::new(false);
    let block_profile = Callback::new(move |id: String| {
        if profile_pending.get() {
            return;
        }
        profile_pending.set(true);
        error.set(None);
        spawn_local(async move {
            match block_user(&id).await {
                Ok(()) => blocked.set(true),
                Err(err) => error.set(Some(err)),
            }
            profile_pending.set(false);
        });
    });

    let toggle_follow = Callback::new(move |profile_item: PublicProfileItem| {
        if profile_pending.get() {
            return;
        }
        profile_pending.set(true);
        error.set(None);
        spawn_local(async move {
            let result = if profile_item.is_following {
                unfollow_target("user", &profile_item.id).await
            } else {
                follow_target("user", &profile_item.id).await
            };
            match result {
                Ok(()) => load.run(profile_item.id.clone()),
                Err(err) => error.set(Some(err)),
            }
            profile_pending.set(false);
        });
    });

    view! {
        <section class="profile-page" data-testid="profile-page">
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            {move || {
                profile.get().map(|profile_item| {
                    let followers = tr_params(
                        "social.followers_count",
                        &[("count", &profile_item.follower_count.to_string())],
                    );
                    let following = tr_params(
                        "social.following_count",
                        &[("count", &profile_item.following_count.to_string())],
                    );
                    let libraries = tr_params(
                        "social.libraries_count",
                        &[("count", &profile_item.library_count.to_string())],
                    );
                    let toggle_item = StoredValue::new(profile_item.clone());
                    let profile_id = profile_item.id.clone();
                    let followers_href = format!("/users/{}/followers", profile_item.id);
                    let is_self = profile_item.is_self;
                    let is_following = profile_item.is_following;
                    let website = profile_item.website.clone();
                    let has_website = !website.is_empty();
                    view! {
                        <div class="profile-card">
                            <h1 dir="auto">{profile_item.display_name.clone()}</h1>
                            <p dir="auto">{profile_item.bio.clone()}</p>
                            <Show when=move || has_website fallback=|| view! { <></> }>
                                <p>
                                    <a
                                        href=website.clone()
                                        target="_blank"
                                        rel="noopener noreferrer"
                                    >
                                        {website.clone()}
                                    </a>
                                </p>
                            </Show>
                            <p class="library-meta">
                                {followers}" · "{following}" · "{libraries}
                            </p>
                            <Show when=move || !is_self fallback=|| view! { <></> }>
                                <button
                                    type="button"
                                    class="btn btn-primary"
                                    disabled=move || profile_pending.get()
                                    on:click=move |_| toggle_follow.run(toggle_item.get_value())
                                >
                                    {move || {
                                        tr(if is_following {
                                            "social.unfollow"
                                        } else {
                                            "social.follow"
                                        })
                                    }}
                                </button>
                                {" "}
                                <button
                                    type="button"
                                    class="btn"
                                    disabled=move || blocked.get() || profile_pending.get()
                                    on:click={
                                        let id = StoredValue::new(profile_id.clone());
                                        move |_| block_profile.run(id.get_value())
                                    }
                                >
                                    {move || {
                                        if blocked.get() {
                                            tr("trust.blocked")
                                        } else {
                                            tr("trust.block")
                                        }
                                    }}
                                </button>
                            </Show>
                            <p class="row-actions">
                                <a
                                    class="btn btn-small"
                                    href=followers_href
                                >
                                    {move || tr("social.followers")}
                                </a>
                            </p>
                        </div>
                    }
                })
            }}
            {move || {
                user_id.get().map(|id| {
                    view! {
                        <h2>{move || tr("post.wall")}</h2>
                        <WallList path=format!("users/{id}/wall") />
                    }
                })
            }}
        </section>
    }
}

/// Library management (gap closure): members list for everyone who
/// can view the library; join-request decisions and invitations for
/// managers (owner / whole-library responsible); ownership transfer
/// and cover upload for the owner. The server enforces every rule;
/// this only renders the controls the caller's context allows.
#[component]
fn LibraryManage(library: LibraryItem) -> impl IntoView {
    let library_id = StoredValue::new(library.id.clone());
    let is_owner = library.is_owner;
    let manages = library.is_owner || library.is_responsible_whole;
    let members: RwSignal<Vec<LibraryMemberItem>> = RwSignal::new(Vec::new());
    let requests: RwSignal<Vec<JoinRequestItem>> = RwSignal::new(Vec::new());
    let invite_email: RwSignal<String> = RwSignal::new(String::new());
    let transfer_target: RwSignal<String> = RwSignal::new(String::new());
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let cover_input: NodeRef<leptos::html::Input> = NodeRef::new();

    let load: Callback<()> = Callback::new(move |()| {
        let id = library_id.get_value();
        spawn_local(async move {
            match list_library_members(&id).await {
                Ok(items) => members.set(items),
                Err(err) => error.set(Some(err)),
            }
            if manages {
                match list_join_requests(&id).await {
                    Ok(items) => requests.set(items),
                    Err(err) => error.set(Some(err)),
                }
            }
        });
    });
    load.run(());

    let decide = Callback::new(move |(request_id, approve): (String, bool)| {
        spawn_local(async move {
            match decide_join_request(&library_id.get_value(), &request_id, approve).await {
                Ok(()) => load.run(()),
                Err(err) => error.set(Some(err)),
            }
        });
    });
    let invite_click = move |_| {
        let email = invite_email.get();
        if !email.contains('@') {
            return;
        }
        spawn_local(async move {
            match lookup_user_by_email(email.trim()).await {
                Ok(user) => match invite_member(&library_id.get_value(), &user.id).await {
                    Ok(_) => {
                        invite_email.set(String::new());
                        notice.set(Some(tr("libraries.invite_sent")));
                        error.set(None);
                    }
                    Err(err) => error.set(Some(err)),
                },
                Err(err) => error.set(Some(err)),
            }
        });
    };
    let transfer_click = move |_| {
        let target = transfer_target.get();
        if target.is_empty() {
            return;
        }
        spawn_local(async move {
            match transfer_ownership(&library_id.get_value(), &target).await {
                Ok(_) => load.run(()),
                Err(err) => error.set(Some(err)),
            }
        });
    };
    let cover_change = move |_| {
        let Some(input) = cover_input.get() else {
            return;
        };
        let Some(files) = input.files() else {
            return;
        };
        let Some(file) = files.get(0) else {
            return;
        };
        spawn_local(async move {
            match upload_library_cover(&library_id.get_value(), &file).await {
                Ok(_) => load.run(()),
                Err(err) => error.set(Some(err)),
            }
        });
    };

    view! {
        <div class="library-manage" data-testid="library-manage">
            <h2>{move || tr("libraries.members")}</h2>
            <Show when=move || notice.get().is_some() fallback=|| view! { <></> }>
                <p class="hint">{move || notice.get().unwrap_or_default()}</p>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <ul class="library-sections">
                <For each=move || members.get() key=|m| m.user_id.clone() let:member>
                    {
                        let href = format!("/users/{}", member.user_id);
                        view! {
                            <li>
                                <a href=href dir="auto">{member.display_name.clone()}</a>
                                {member.is_owner.then(|| {
                                    view! {
                                        {" · "}
                                        <span class="feed-meta">{tr("libraries.owner")}</span>
                                    }
                                })}
                                {member.is_responsible_whole.then(|| {
                                    view! {
                                        {" · "}
                                        <span class="feed-meta">
                                            {tr("libraries.responsible")}
                                        </span>
                                    }
                                })}
                            </li>
                        }
                    }
                </For>
            </ul>

            <Show when=move || manages fallback=|| view! { <></> }>
                <h3>{move || tr("libraries.join_requests")}</h3>
                <For each=move || requests.get() key=|r| r.id.clone() let:request>
                    {
                        let approve_id = StoredValue::new(request.id.clone());
                        let reject_id = StoredValue::new(request.id.clone());
                        view! {
                            <div class="feed-rail-row">
                                <span dir="auto">{request.display_name.clone()}</span>
                                <span class="feed-meta" dir="auto">
                                    {request.message.clone()}
                                </span>
                                <button
                                    type="button"
                                    class="btn btn-primary btn-small"
                                    on:click=move |_| {
                                        decide.run((approve_id.get_value(), true))
                                    }
                                >
                                    {move || tr("libraries.approve")}
                                </button>
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    on:click=move |_| {
                                        decide.run((reject_id.get_value(), false))
                                    }
                                >
                                    {move || tr("libraries.reject")}
                                </button>
                            </div>
                        }
                    }
                </For>
                <div class="library-create">
                    <input
                        type="email"
                        placeholder=move || tr("libraries.invite_email_placeholder")
                        prop:value=move || invite_email.get()
                        on:input=move |ev| invite_email.set(event_target_value(&ev))
                    />
                    <button type="button" class="btn" on:click=invite_click>
                        {move || tr("libraries.invite_member")}
                    </button>
                </div>
            </Show>

            <Show when=move || is_owner fallback=|| view! { <></> }>
                <div class="library-create">
                    <select
                        aria-label=move || tr("libraries.transfer_ownership")
                        on:change=move |ev| transfer_target.set(event_target_value(&ev))
                    >
                        <option value="">{move || tr("libraries.transfer_ownership")}</option>
                        <For
                            each=move || {
                                members.get().into_iter().filter(|m| !m.is_owner).collect::<Vec<_>>()
                            }
                            key=|m| m.user_id.clone()
                            let:member
                        >
                            <option value=member.user_id.clone()>
                                {member.display_name.clone()}
                            </option>
                        </For>
                    </select>
                    <button type="button" class="btn" on:click=transfer_click>
                        {move || tr("libraries.transfer_ownership")}
                    </button>
                    <label class="btn">
                        {move || tr("libraries.upload_cover")}
                        <input
                            type="file"
                            accept="image/*"
                            hidden=true
                            node_ref=cover_input
                            on:change=cover_change
                        />
                    </label>
                </div>
            </Show>
        </div>
    }
}

/// Followers of one user (`/users/:id/followers`).
#[component]
pub fn FollowersPage() -> impl IntoView {
    let params = use_params_map();
    let user_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let followers: RwSignal<Vec<FollowTargetItem>> = RwSignal::new(Vec::new());
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    Effect::new(move |_| {
        if let Some(id) = user_id.get() {
            spawn_local(async move {
                match list_followers(&id).await {
                    Ok(items) => followers.set(items),
                    Err(err) => error.set(Some(err)),
                }
            });
        }
    });
    view! {
        <section class="profile-page" data-testid="followers-page">
            <h1>{move || tr("social.followers")}</h1>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || followers.get().is_empty() fallback=|| view! { <></> }>
                <p class="hint">{move || tr("social.followers_empty")}</p>
            </Show>
            <div class="feed-list">
                <For each=move || followers.get() key=|f| f.target_id.clone() let:follower>
                    {
                        let href = format!("/users/{}", follower.target_id);
                        view! {
                            <article class="feed-card">
                                <a href=href dir="auto">{follower.name.clone()}</a>
                            </article>
                        }
                    }
                </For>
            </div>
        </section>
    }
}

/// Who/what the caller follows (`/me/following`).
#[component]
pub fn FollowingPage() -> impl IntoView {
    let following: RwSignal<Vec<FollowTargetItem>> = RwSignal::new(Vec::new());
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    spawn_local(async move {
        match list_my_following().await {
            Ok(items) => following.set(items),
            Err(err) => error.set(Some(err)),
        }
    });
    view! {
        <section class="profile-page" data-testid="following-page">
            <h1>{move || tr("social.following")}</h1>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <Show when=move || following.get().is_empty() fallback=|| view! { <></> }>
                <p class="hint">{move || tr("social.following_empty")}</p>
            </Show>
            <div class="feed-list">
                <For
                    each=move || following.get()
                    key=|f| format!("{}-{}", f.target_kind, f.target_id)
                    let:target
                >
                    {
                        let href = match target.target_kind.as_str() {
                            "library" => Some(format!("/libraries/{}", target.target_id)),
                            "user" => Some(format!("/users/{}", target.target_id)),
                            _ => None,
                        };
                        view! {
                            <article class="feed-card">
                                <span class="feed-kind-chip">
                                    {tr(&format!("search.type.{}", target.target_kind))}
                                </span>
                                {" "}
                                {match href {
                                    Some(href) => {
                                        view! {
                                            <a href=href dir="auto">{target.name.clone()}</a>
                                        }
                                            .into_any()
                                    }
                                    None => {
                                        view! { <span dir="auto">{target.name.clone()}</span> }
                                            .into_any()
                                    }
                                }}
                            </article>
                        }
                    }
                </For>
            </div>
        </section>
    }
}
