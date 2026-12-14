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
    ApiError, LibraryContentItem, LibraryItem, LibrarySectionItem, PublicProfileItem,
    create_library, follow_target, get_library, get_public_profile, join_library, leave_library,
    list_libraries, list_library_content, list_library_sections, unfollow_target,
};
use crate::components::icons::Icon;
use crate::i18n::{tr, tr_params};

#[component]
pub fn LibrariesPage() -> impl IntoView {
    let libraries: RwSignal<Vec<LibraryItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let new_name: RwSignal<String> = RwSignal::new(String::new());
    let new_description: RwSignal<String> = RwSignal::new(String::new());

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

    let create_click = move |_| {
        let name = new_name.get();
        let description = new_description.get();
        if name.trim().is_empty() {
            return;
        }
        spawn_local(async move {
            match create_library(name.trim(), description.trim()).await {
                Ok(_) => {
                    new_name.set(String::new());
                    new_description.set(String::new());
                    load.run(());
                }
                Err(err) => error.set(Some(err)),
            }
        });
    };

    let join_click = Callback::new(move |id: String| {
        spawn_local(async move {
            if join_library(&id).await.is_ok() {
                load.run(());
            }
        });
    });
    let leave_click = Callback::new(move |id: String| {
        spawn_local(async move {
            if leave_library(&id).await.is_ok() {
                load.run(());
            }
        });
    });
    let follow_click = Callback::new(move |id: String| {
        spawn_local(async move {
            let _ = follow_target("library", &id).await;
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
                    on:click=create_click
                >
                    {move || tr("libraries.create")}
                </button>
            </div>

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
                                                        on:click=move |_| leave_click.run(leave_id.get_value())
                                                    >
                                                        {move || tr("libraries.leave")}
                                                    </button>
                                                </Show>
                                            }
                                        }
                                    >
                                        <button
                                            type="button"
                                            class="btn btn-primary"
                                            on:click=move |_| join_click.run(join_id.get_value())
                                        >
                                            {move || tr("libraries.join")}
                                        </button>
                                    </Show>
                                    <button
                                        type="button"
                                        class="btn"
                                        on:click=move |_| follow_click.run(follow_id.get_value())
                                    >
                                        {move || tr("social.follow")}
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
                if let Ok(items) = list_library_sections(&id).await {
                    sections.set(items);
                }
                if let Ok(items) = list_library_content(&id).await {
                    content.set(items);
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
                    view! {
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
                                <td>{item.sharing_mode.clone()}</td>
                            </tr>
                        </For>
                    </tbody>
                </table>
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

    let toggle_follow = Callback::new(move |profile_item: PublicProfileItem| {
        spawn_local(async move {
            let result = if profile_item.is_following {
                unfollow_target("user", &profile_item.id).await
            } else {
                follow_target("user", &profile_item.id).await
            };
            if result.is_ok() {
                load.run(profile_item.id.clone());
            }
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
                    let is_self = profile_item.is_self;
                    let is_following = profile_item.is_following;
                    view! {
                        <div class="profile-card">
                            <h1 dir="auto">{profile_item.display_name.clone()}</h1>
                            <p dir="auto">{profile_item.bio.clone()}</p>
                            <Show
                                when=move || !profile_item.website.is_empty()
                                fallback=|| view! { <></> }
                            >
                                <p>
                                    <a
                                        href=profile_item.website.clone()
                                        target="_blank"
                                        rel="noopener noreferrer"
                                    >
                                        {profile_item.website.clone()}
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
                            </Show>
                        </div>
                    }
                })
            }}
        </section>
    }
}
