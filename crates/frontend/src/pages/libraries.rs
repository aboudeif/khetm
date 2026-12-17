//! Libraries pages (`/libraries`, `/libraries/:id`) — Phase UI-3
//! Library discovery and Library Home (plan §3.4, §5.4).
//!
//! Discovery: server-side name/description search (`q`) and an
//! all/mine filter (`mine`) over `GET /libraries`; cards render
//! only returned data (cover, name, description, visibility,
//! membership policy, member/section/content counts, the caller's
//! membership/join-request state). The library DTO carries no
//! follower count and no `is_following`, so follow state is seeded
//! from `GET /me/following?kind=library` — real data, never
//! guessed (documented gap, docs/implementation/ui-3-libraries.md).
//!
//! Library Home hierarchy: cover + identity, membership/follower
//! actions, sections navigation (server-side section filter),
//! content browser, activity wall, contributions, members, then a
//! visually separated management area rendered only for the scopes
//! the backend authorizes (owner/admin, whole-library responsible,
//! section responsible). Libraries reference user-owned files;
//! they never own them. Sections are one level only.
//!
//! Authorization is the server's; these pages only render what the
//! API returns, and every mutation is single-flight with a pending
//! state, a localized error on failure, and a refresh on success
//! (plan §7). Components are deliberately small: inlining the page
//! into one `view!` tree made release builds compile for tens of
//! minutes through deeply nested tachys view types (UI-2 lesson).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use leptos::prelude::*;
use leptos_router::hooks::{use_navigate, use_params_map};
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionItem, FileItem, InvitationItem, JoinRequestItem, LibraryContentItem,
    LibraryItem, LibraryMemberItem, LibrarySectionItem, NodeSummaryItem, ResponsibilityItem,
    add_library_content, assign_responsible, cancel_join_request, create_library,
    create_library_section, decide_join_request, delete_library, delete_library_cover,
    delete_library_section, fetch_contributions, get_library, invite_member, join_library,
    leave_library, list_join_requests, list_libraries_page, list_library_content,
    list_library_invitations, list_library_members, list_library_members_page,
    list_library_sections, list_my_following_page, list_responsibilities, lookup_user_by_email,
    my_invitations, my_join_requests, remove_library_content, remove_library_member,
    remove_responsible, request_join_library, respond_invitation, revoke_library_invitation,
    transfer_ownership, update_library, update_library_section, upload_library_cover, use_session,
};
use crate::components::contributions::{ContributionCard, ContributionForm, ContributionFormMode};
use crate::components::icons::Icon;
use crate::components::social::{
    FollowButton, NodePreview, PersonIdentity, ReportButton, file_icon_kind, file_type_badge,
    library_visibility_label, membership_policy_label,
};
use crate::format::{format_datetime_ms, format_relative_now_ms, format_size};
use crate::i18n::{tr, tr_now, tr_params};
use crate::pages::feed::{PostComposer, WallList};

/// Bounds for the add-content picker scan, mirroring the post
/// composer picker (UI-2): the caller's own files/folders across
/// cursor pages. There is no endpoint enumerating other users'
/// Public nodes, so those remain addable through the API by a
/// scope manager but are not listed here (documented gap).
/// Monotonic load generation: only the latest load may write
/// its results, so a slow initial fetch can never overwrite a
/// post-mutation refresh (and vice versa). Plain atomics, not
/// signals — reading a disposed signal inside an async task
/// panics, an atomic never does.
type Generation = Arc<AtomicU64>;

fn next_generation(generation: &Generation) -> u64 {
    generation.fetch_add(1, Ordering::SeqCst) + 1
}

fn is_current(generation: &Generation, mine: u64) -> bool {
    generation.load(Ordering::SeqCst) == mine
}

const PICKER_MAX_PAGES: usize = 10;
const PICKER_MAX_RESULTS: usize = 20;

/// Whether the caller manages the whole library structure
/// (owner, admin, or whole-library responsible) — mirrors the
/// backend `manages_whole`; the server re-checks every call.
fn manages_whole(library: &LibraryItem, is_admin: bool) -> bool {
    is_admin || library.is_owner || library.is_responsible_whole
}

/// Whether the caller manages content in one section's scope
/// (`None` = unsectioned area, whole-library managers only) —
/// mirrors the backend `manages_scope`.
fn manages_scope(library: &LibraryItem, is_admin: bool, section_id: Option<&str>) -> bool {
    if manages_whole(library, is_admin) {
        return true;
    }
    match section_id {
        Some(section_id) => library
            .responsible_section_ids
            .iter()
            .any(|id| id == section_id),
        None => false,
    }
}

/// Whether the caller sees any management control at all.
fn has_management_scope(library: &LibraryItem, is_admin: bool) -> bool {
    manages_whole(library, is_admin) || !library.responsible_section_ids.is_empty()
}

/// One membership mutation, run through the shared
/// pending/error/refresh path.
#[derive(Clone, Copy)]
enum LibraryAction {
    Join,
    Leave,
    Request,
    CancelRequest,
}

/// Run one membership action against the API.
async fn run_library_action(id: &str, action: LibraryAction) -> Result<(), ApiError> {
    match action {
        LibraryAction::Join => join_library(id).await.map(|_| ()),
        LibraryAction::Leave => leave_library(id).await,
        LibraryAction::Request => request_join_library(id, "").await.map(|_| ()),
        LibraryAction::CancelRequest => cancel_join_request(id).await,
    }
}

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

/// Shared success notice.
#[component]
fn NoticeBanner(notice: RwSignal<Option<String>>) -> impl IntoView {
    view! {
        <Show when=move || notice.get().is_some() fallback=|| view! { <></> }>
            <p class="success" role="status">
                {move || notice.get().unwrap_or_default()}
            </p>
        </Show>
    }
}

// ---------------------------------------------------------------------------
// Library discovery (`/libraries`)
// ---------------------------------------------------------------------------

#[component]
pub fn LibrariesPage() -> impl IntoView {
    let session = use_session();
    let resolved = crate::api::use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let libraries: RwSignal<Vec<LibraryItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let invitations: RwSignal<Vec<InvitationItem>> = RwSignal::new(Vec::new());
    let my_requests: RwSignal<Vec<JoinRequestItem>> = RwSignal::new(Vec::new());
    // Follow state seeded from /me/following?kind=library because
    // the library DTO has no is_following (documented gap).
    let followed: RwSignal<Vec<String>> = RwSignal::new(Vec::new());
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let query: RwSignal<String> = RwSignal::new(String::new());
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    // "all" | "mine" discovery filter.
    let filter: RwSignal<String> = RwSignal::new("all".to_string());

    let load_generation: Generation = Arc::new(AtomicU64::new(0));
    let load: Callback<()> = Callback::new(move |()| {
        loading.set(true);
        let search = query.get();
        let mine = filter.get() == "mine";
        let generation = load_generation.clone();
        let mine_generation = next_generation(&generation);
        spawn_local(async move {
            match list_libraries_page(Some(search.as_str()), mine, None).await {
                Ok(page) => {
                    if is_current(&generation, mine_generation) {
                        error.set(None);
                        next_token.set(page.next_page_token);
                        libraries.set(page.items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine_generation) {
                        error.set(Some(err));
                    }
                }
            }
            if session.get_untracked().is_some() {
                // Seed follow state from the DTO when present; the
                // following list is only a fallback for older DTOs.
                match list_my_following_page(Some("library"), None).await {
                    Ok(page) => {
                        if is_current(&generation, mine_generation) {
                            followed
                                .set(page.items.into_iter().map(|item| item.target_id).collect());
                        }
                    }
                    Err(err) => {
                        if is_current(&generation, mine_generation) {
                            error.set(Some(err));
                        }
                    }
                }
            }
            if is_current(&generation, mine_generation) {
                loading.set(false);
            }
        });
    });
    load.run(());
    let inbox_generation: Generation = Arc::new(AtomicU64::new(0));
    let load_inbox: Callback<()> = Callback::new(move |()| {
        if session.get_untracked().is_none() {
            return;
        }
        let generation = inbox_generation.clone();
        let mine_generation = next_generation(&generation);
        spawn_local(async move {
            match my_invitations().await {
                Ok(items) => {
                    if is_current(&generation, mine_generation) {
                        invitations.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine_generation) {
                        error.set(Some(err));
                    }
                }
            }
            match my_join_requests().await {
                Ok(items) => {
                    if is_current(&generation, mine_generation) {
                        my_requests.set(
                            items
                                .into_iter()
                                .filter(|item| item.status == "pending")
                                .collect(),
                        );
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine_generation) {
                        error.set(Some(err));
                    }
                }
            }
        });
    });
    load_inbox.run(());
    // Session probe may resolve after mount; (re)load the inbox
    // once the caller is known, or invitations never appear.
    Effect::new(move |_| {
        if resolved.get() && session.get().is_some() {
            load_inbox.run(());
        }
    });

    let create: Callback<(String, String, String, String)> = Callback::new(
        move |(name, description, visibility, policy): (String, String, String, String)| {
            if pending.get().is_some() {
                return;
            }
            pending.set(Some("create".to_string()));
            error.set(None);
            notice.set(None);
            spawn_local(async move {
                match create_library(&name, &description, &visibility, &policy).await {
                    Ok(_) => {
                        notice.set(Some(tr_now("libraries.created")));
                        load.run(());
                    }
                    Err(err) => error.set(Some(err)),
                }
                pending.set(None);
            });
        },
    );

    // Shared runner for join/leave/request/cancel: pending guard,
    // localized error on failure, list + inbox refresh on success.
    let act: Callback<(String, LibraryAction)> =
        Callback::new(move |(id, action): (String, LibraryAction)| {
            if pending.get().is_some() {
                return;
            }
            pending.set(Some(id.clone()));
            error.set(None);
            notice.set(None);
            spawn_local(async move {
                match run_library_action(&id, action).await {
                    Ok(()) => {
                        if matches!(action, LibraryAction::Request) {
                            notice.set(Some(tr_now("libraries.request_sent")));
                        }
                        load.run(());
                        load_inbox.run(());
                    }
                    Err(err) => error.set(Some(err)),
                }
                pending.set(None);
            });
        });
    let respond: Callback<(String, bool)> = Callback::new(move |(id, accept): (String, bool)| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some(id.clone()));
        error.set(None);
        spawn_local(async move {
            match respond_invitation(&id, accept).await {
                Ok(()) => {
                    load.run(());
                    load_inbox.run(());
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });
    let load_more = move |_| {
        let Some(token) = next_token.get() else {
            return;
        };
        let search = query.get();
        let mine = filter.get() == "mine";
        loading.set(true);
        spawn_local(async move {
            match list_libraries_page(Some(search.as_str()), mine, Some(token.as_str())).await {
                Ok(page) => {
                    next_token.set(page.next_page_token);
                    libraries.update(|items| items.extend(page.items));
                }
                Err(err) => error.set(Some(err)),
            }
            loading.set(false);
        });
    };
    let follow_changed: Callback<(String, bool)> =
        Callback::new(move |(id, is_following): (String, bool)| {
            followed.update(|ids| {
                if is_following {
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                } else {
                    ids.retain(|candidate| candidate != &id);
                }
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

            <Show when=move || anonymous.get() fallback=move || view! {
                <InvitationsPanel invitations=invitations pending=pending respond=respond />
                <MyJoinRequestsPanel requests=my_requests pending=pending act=act />
                <CreateLibraryForm pending=pending on_create=create />
            }>
                <crate::components::states::SignInPrompt message_key="auth.sign_in_to_create_library" />
            </Show>
            <p class="hint">{move || tr("libraries.follow_not_join")}</p>
            <DiscoveryControls query=query filter=filter loading=loading on_search=load />

            <NoticeBanner notice=notice />
            <ErrorBanner error=error />
            <Show
                when=move || loading.get() && libraries.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show
                when=move || !loading.get() && libraries.get().is_empty()
                fallback=|| view! { <></> }
            >
                <div class="empty-state-card" data-testid="libraries-empty">
                    <Icon kind="library" />
                    <p>
                        {move || {
                            tr(if query.get().trim().is_empty() && filter.get() == "all" {
                                "libraries.empty"
                            } else {
                                "libraries.no_results"
                            })
                        }}
                    </p>
                </div>
            </Show>

            <div class="library-grid">
                {move || {
                    let followed_ids = followed.get();
                    libraries
                        .get()
                        .into_iter()
                        .map(|library| {
                            let initial_following = followed_ids.contains(&library.id);
                            view! {
                                <LibraryCard
                                    library=library
                                    initial_following=initial_following
                                    pending=pending
                                    act=act
                                    follow_changed=follow_changed
                                />
                            }
                        })
                        .collect_view()
                }}
            </div>
            <Show when=move || next_token.get().is_some() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn"
                    data-testid="libraries-load-more"
                    disabled=move || loading.get()
                    on:click=load_more
                >
                    {move || tr("files.load_more")}
                </button>
            </Show>
        </section>
    }
}

/// Pending invitations addressed to the caller.
#[component]
fn InvitationsPanel(
    invitations: RwSignal<Vec<InvitationItem>>,
    pending: RwSignal<Option<String>>,
    #[prop(into)] respond: Callback<(String, bool)>,
) -> impl IntoView {
    view! {
        <Show when=move || !invitations.get().is_empty() fallback=|| view! { <></> }>
            <div class="feed-card" data-testid="library-invitations">
                <h2>{move || tr("libraries.invitations")}</h2>
                {move || {
                    invitations
                        .get()
                        .into_iter()
                        .map(|invitation| {
                            let accept_id = invitation.id.clone();
                            let decline_id = invitation.id.clone();
                            let library_name = invitation.library_name.clone();
                            let invited_by = invitation.invited_by_name.clone();
                            view! {
                                <div class="feed-rail-row">
                                    <span dir="auto">
                                        {tr_params(
                                            "libraries.invited_to",
                                            &[("library", library_name.as_str())],
                                        )}
                                        {(!invited_by.is_empty()).then(|| {
                                            view! {
                                                {" · "}
                                                <span class="feed-meta" dir="auto">
                                                    {tr_params(
                                                        "libraries.invited_by",
                                                        &[("name", invited_by.as_str())],
                                                    )}
                                                </span>
                                            }
                                        })}
                                    </span>
                                    <button
                                        type="button"
                                        class="btn btn-primary btn-small"
                                        data-testid="invitation-accept"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            respond.run((accept_id.clone(), true))
                                        }
                                    >
                                        {move || tr("libraries.accept")}
                                    </button>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        data-testid="invitation-decline"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            respond.run((decline_id.clone(), false))
                                        }
                                    >
                                        {move || tr("libraries.decline")}
                                    </button>
                                </div>
                            }
                        })
                        .collect_view()
                }}
            </div>
        </Show>
    }
}

/// The caller's own pending join requests, with cancel.
#[component]
fn MyJoinRequestsPanel(
    requests: RwSignal<Vec<JoinRequestItem>>,
    pending: RwSignal<Option<String>>,
    #[prop(into)] act: Callback<(String, LibraryAction)>,
) -> impl IntoView {
    view! {
        <Show when=move || !requests.get().is_empty() fallback=|| view! { <></> }>
            <div class="feed-card" data-testid="my-join-requests">
                <h2>{move || tr("libraries.my_requests")}</h2>
                {move || {
                    requests
                        .get()
                        .into_iter()
                        .map(|request| {
                            let library_id = request.library_id.clone();
                            let library_name = request.library_name.clone();
                            view! {
                                <div class="feed-rail-row">
                                    <span dir="auto">{library_name}</span>
                                    <span class="feed-meta">
                                        {move || tr("libraries.request_pending")}
                                    </span>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        data-testid="join-request-cancel"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            act.run((
                                                library_id.clone(),
                                                LibraryAction::CancelRequest,
                                            ))
                                        }
                                    >
                                        {move || tr("libraries.cancel_request")}
                                    </button>
                                </div>
                            }
                        })
                        .collect_view()
                }}
            </div>
        </Show>
    }
}

/// Create-library form: name, description, visibility and
/// membership policy (all backend-validated).
#[component]
fn CreateLibraryForm(
    pending: RwSignal<Option<String>>,
    #[prop(into)] on_create: Callback<(String, String, String, String)>,
) -> impl IntoView {
    let name: RwSignal<String> = RwSignal::new(String::new());
    let description: RwSignal<String> = RwSignal::new(String::new());
    let visibility: RwSignal<String> = RwSignal::new("public".to_string());
    let policy: RwSignal<String> = RwSignal::new("open".to_string());
    view! {
        <form
            class="library-create-form feed-card"
            data-testid="library-create-form"
            aria-label=move || tr("libraries.create")
            on:submit=move |ev| {
                ev.prevent_default();
                if name.get().trim().is_empty() || pending.get().is_some() {
                    return;
                }
                on_create.run((
                    name.get().trim().to_string(),
                    description.get().trim().to_string(),
                    visibility.get(),
                    policy.get(),
                ));
                name.set(String::new());
                description.set(String::new());
            }
        >
            <h2>{move || tr("libraries.create")}</h2>
            <div class="library-create">
                <input
                    type="text"
                    data-testid="library-new-name"
                    maxlength="100"
                    aria-label=move || tr("libraries.name_placeholder")
                    placeholder=move || tr("libraries.name_placeholder")
                    prop:value=move || name.get()
                    on:input=move |ev| name.set(event_target_value(&ev))
                />
                <input
                    type="text"
                    data-testid="library-new-description"
                    aria-label=move || tr("libraries.description_placeholder")
                    placeholder=move || tr("libraries.description_placeholder")
                    prop:value=move || description.get()
                    on:input=move |ev| description.set(event_target_value(&ev))
                />
            </div>
            <div class="library-create">
                <label>
                    {move || tr("libraries.visibility")}
                    <select
                        data-testid="library-new-visibility"
                        prop:value=move || visibility.get()
                        on:change=move |ev| visibility.set(event_target_value(&ev))
                    >
                        <option value="public">
                            {move || tr("libraries.visibility_public")}
                        </option>
                        <option value="members">
                            {move || tr("libraries.visibility_members")}
                        </option>
                    </select>
                </label>
                <label>
                    {move || tr("libraries.membership_policy")}
                    <select
                        data-testid="library-new-policy"
                        prop:value=move || policy.get()
                        on:change=move |ev| policy.set(event_target_value(&ev))
                    >
                        <option value="open">{move || tr("libraries.policy_open")}</option>
                        <option value="approval">
                            {move || tr("libraries.policy_approval")}
                        </option>
                        <option value="invitation">
                            {move || tr("libraries.policy_invitation")}
                        </option>
                    </select>
                </label>
                <button
                    type="submit"
                    class="btn btn-primary"
                    data-testid="library-create"
                    disabled=move || pending.get().is_some() || name.get().trim().is_empty()
                >
                    {move || tr("libraries.create")}
                </button>
            </div>
        </form>
    }
}

/// Discovery search + all/mine filter (backend `q` / `mine`).
#[component]
fn DiscoveryControls(
    query: RwSignal<String>,
    filter: RwSignal<String>,
    loading: RwSignal<bool>,
    #[prop(into)] on_search: Callback<()>,
) -> impl IntoView {
    view! {
        <div class="library-discovery-controls">
            <form
                class="library-search"
                role="search"
                on:submit=move |ev| {
                    ev.prevent_default();
                    on_search.run(());
                }
            >
                <label>
                    <span class="visually-hidden">
                        {move || tr("libraries.search_placeholder")}
                    </span>
                    <input
                        type="search"
                        data-testid="library-search"
                        placeholder=move || tr("libraries.search_placeholder")
                        prop:value=move || query.get()
                        on:input=move |ev| query.set(event_target_value(&ev))
                    />
                </label>
                <button
                    type="submit"
                    class="btn"
                    data-testid="library-search-submit"
                    disabled=move || loading.get()
                >
                    {move || tr("nav.search")}
                </button>
            </form>
            <div
                class="library-filter-pills"
                role="group"
                aria-label=move || tr("libraries.filter_label")
            >
                <button
                    type="button"
                    class="btn btn-small"
                    class:btn-primary=move || filter.get() == "all"
                    data-testid="library-filter-all"
                    aria-pressed=move || (filter.get() == "all").to_string()
                    on:click=move |_| {
                        filter.set("all".to_string());
                        on_search.run(());
                    }
                >
                    {move || tr("libraries.filter_all")}
                </button>
                <button
                    type="button"
                    class="btn btn-small"
                    class:btn-primary=move || filter.get() == "mine"
                    data-testid="library-filter-mine"
                    disabled=crate::api::is_anonymous
                    title=move || if crate::api::is_anonymous() { tr("auth.sign_in_to_create_library") } else { String::new() }
                    aria-pressed=move || (filter.get() == "mine").to_string()
                    on:click=move |_| {
                        filter.set("mine".to_string());
                        on_search.run(());
                    }
                >
                    {move || tr("libraries.filter_mine")}
                </button>
            </div>
        </div>
    }
}

/// Membership action buttons for one library (join / request /
/// cancel / leave / invitation-only), shared by the discovery
/// card and the Library Home header. Renders from returned state
/// only; the server enforces the policy.
#[component]
fn MembershipActions(
    library: LibraryItem,
    pending: RwSignal<Option<String>>,
    #[prop(into)] act: Callback<(String, LibraryAction)>,
) -> impl IntoView {
    let library_id = library.id.clone();
    let is_member = library.is_member;
    let is_owner = library.is_owner;
    let policy = library.membership_policy.clone();
    let request_pending = library.join_request_status.as_deref() == Some("pending");
    let has_invitation = library.has_pending_invitation;
    if crate::api::is_anonymous() && !is_member {
        return view! {
            <a class="btn btn-primary btn-small" href="/login" data-testid="library-join-sign-in">
                {move || tr("libraries.join")}
            </a>
        }
        .into_any();
    }
    view! {
        {if is_member {
            view! {
                <span class="feed-kind-chip" data-testid="library-member-badge">
                    {move || {
                        tr(if is_owner {
                            "libraries.owner"
                        } else {
                            "libraries.member"
                        })
                    }}
                </span>
                {(!is_owner).then(|| {
                    view! {
                        <button
                            type="button"
                            class="btn btn-small"
                            data-testid="library-leave"
                            disabled=move || pending.get().is_some()
                            on:click=move |_| {
                                act.run((library_id.clone(), LibraryAction::Leave))
                            }
                        >
                            {move || tr("libraries.leave")}
                        </button>
                    }
                })}
            }
                .into_any()
        } else if has_invitation {
            view! {
                <span class="feed-kind-chip" data-testid="library-invited-badge">
                    {move || tr("libraries.invitation_pending")}
                </span>
            }
                .into_any()
        } else {
            match policy.as_str() {
                "approval" if request_pending => view! {
                    <span class="feed-kind-chip">
                        {move || tr("libraries.request_pending")}
                    </span>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="library-request-cancel"
                        disabled=move || pending.get().is_some()
                        on:click=move |_| {
                            act.run((library_id.clone(), LibraryAction::CancelRequest))
                        }
                    >
                        {move || tr("libraries.cancel_request")}
                    </button>
                }
                    .into_any(),
                "approval" => view! {
                    <button
                        type="button"
                        class="btn btn-primary btn-small"
                        data-testid="library-request-join"
                        disabled=move || pending.get().is_some()
                        on:click=move |_| {
                            act.run((library_id.clone(), LibraryAction::Request))
                        }
                    >
                        {move || tr("libraries.request_join")}
                    </button>
                }
                    .into_any(),
                "invitation" => view! {
                    <button type="button" class="btn btn-small" disabled=true>
                        {move || tr("libraries.invitation_only")}
                    </button>
                }
                    .into_any(),
                _ => view! {
                    <button
                        type="button"
                        class="btn btn-primary btn-small"
                        data-testid="library-join"
                        disabled=move || pending.get().is_some()
                        on:click=move |_| {
                            act.run((library_id.clone(), LibraryAction::Join))
                        }
                    >
                        {move || tr("libraries.join")}
                    </button>
                }
                    .into_any(),
            }
        }}
    }
}

/// One library discovery card: cover (or identity placeholder),
/// name, description, visibility/policy, counts, membership and
/// follow actions. Only DTO fields are rendered.
#[component]
fn LibraryCard(
    library: LibraryItem,
    initial_following: bool,
    pending: RwSignal<Option<String>>,
    #[prop(into)] act: Callback<(String, LibraryAction)>,
    #[prop(into)] follow_changed: Callback<(String, bool)>,
) -> impl IntoView {
    let href = format!("/libraries/{}", library.id);
    let library_id = library.id.clone();
    let cover_url = library.cover_url.clone();
    let visibility = library_visibility_label(&library.visibility);
    let policy = membership_policy_label(&library.membership_policy);
    let members = library.member_count.to_string();
    let sections = library.section_count.to_string();
    let content = library.content_count.to_string();
    let description = library.description.clone();
    view! {
        <article class="library-card" data-testid="library-card">
            {match cover_url {
                Some(url) => view! {
                    <img class="library-cover" src=url alt="" loading="lazy" />
                }
                    .into_any(),
                None => view! {
                    <div class="library-cover library-cover-placeholder" aria-hidden="true">
                        <Icon kind="library" />
                    </div>
                }
                    .into_any(),
            }}
            <h2 dir="auto">
                <a href=href data-testid="library-card-link">
                    {library.name.clone()}
                </a>
            </h2>
            {(!description.is_empty()).then(|| {
                view! {
                    <p class="library-card-description" dir="auto">
                        {description}
                    </p>
                }
            })}
            <p class="library-meta">
                <span class="feed-kind-chip">{visibility}</span>
                {" "}
                <span class="feed-kind-chip">{policy}</span>
            </p>
            <p class="library-meta">
                {move || {
                    tr_params("libraries.members_count", &[("count", members.as_str())])
                }}
                {" · "}
                {move || {
                    tr_params("libraries.sections_count", &[("count", sections.as_str())])
                }}
                {" · "}
                {move || {
                    tr_params("libraries.content_count", &[("count", content.as_str())])
                }}
                {" · "}
                {move || {
                    tr_params(
                        "libraries.followers_count",
                        &[("count", library.follower_count.to_string().as_str())],
                    )
                }}
            </p>
            <p class="library-meta">
                {match library.owner_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity user_id=library.owner_id.clone() name=library.owner_name.clone() avatar_url=url />
                    }.into_any(),
                    None => view! {
                        <PersonIdentity user_id=library.owner_id.clone() name=library.owner_name.clone() />
                    }.into_any(),
                }}
            </p>
            <div class="row-actions">
                <MembershipActions library=library.clone() pending=pending act=act />
                <FollowButton
                    target_kind="library"
                    target_id=library.id.clone()
                    initial_following=initial_following
                    test_id="library-follow-toggle"
                    on_changed=Callback::new(move |is_following: bool| {
                        follow_changed.run((library_id.clone(), is_following))
                    })
                />
            </div>
        </article>
    }
}

// ---------------------------------------------------------------------------
// Library Home (`/libraries/:id`)
// ---------------------------------------------------------------------------

#[component]
pub fn LibraryPage() -> impl IntoView {
    let params = use_params_map();
    let library_id = Signal::derive(move || params.get().get("id").filter(|id| !id.is_empty()));
    let session = use_session();
    let is_admin = Signal::derive(move || {
        session
            .get()
            .is_some_and(|user| user.role.eq_ignore_ascii_case("admin"))
    });
    let session_user_id = Signal::derive(move || session.get().map(|user| user.id));
    let library: RwSignal<Option<LibraryItem>> = RwSignal::new(None);
    let sections: RwSignal<Vec<LibrarySectionItem>> = RwSignal::new(Vec::new());
    let contributions: RwSignal<Vec<ContributionItem>> = RwSignal::new(Vec::new());
    let following: RwSignal<bool> = RwSignal::new(false);
    let loading: RwSignal<bool> = RwSignal::new(true);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    // Selected section filter: None = all, Some("none") =
    // unsectioned, Some(id) = one section (server filter values).
    let selected_section: RwSignal<Option<String>> = RwSignal::new(None);
    let wall_reload: RwSignal<u64> = RwSignal::new(0);
    // Bumped after any management/content mutation so every panel
    // refetches its slice from the server.
    let reload_key: RwSignal<u64> = RwSignal::new(0);

    let load_generation: Generation = Arc::new(AtomicU64::new(0));
    let load: Callback<String> = Callback::new(move |id: String| {
        loading.set(true);
        let generation = load_generation.clone();
        let mine = next_generation(&generation);
        spawn_local(async move {
            match get_library(&id).await {
                Ok(item) => {
                    if is_current(&generation, mine) {
                        error.set(None);
                        library.set(Some(item));
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            match list_library_sections(&id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        sections.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            match fetch_contributions("library", &id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        contributions.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            if session.get_untracked().is_some() {
                match list_my_following_page(Some("library"), None).await {
                    Ok(page) => {
                        if is_current(&generation, mine) {
                            following.set(page.items.iter().any(|item| item.target_id == id));
                        }
                    }
                    Err(err) => {
                        if is_current(&generation, mine) {
                            error.set(Some(err));
                        }
                    }
                }
            }
            if is_current(&generation, mine) {
                loading.set(false);
            }
        });
    });
    Effect::new(move |_| {
        if let Some(id) = library_id.get() {
            load.run(id);
        }
    });
    // Management/content mutations bump reload_key; refetch the
    // library + sections + contributions slice (panels refetch
    // their own slices from the same key).
    Effect::new(move |previous: Option<u64>| {
        let key = reload_key.get();
        if previous.is_some_and(|old| old != key)
            && let Some(id) = library_id.get_untracked()
        {
            load.run(id);
        }
        key
    });

    // The body mounts once per library id. Recreating it on
    // every refresh disposed child form state mid-interaction
    // and panicked async tasks reading disposed StoredValues;
    // live fields (header, membership, scope) read the
    // `library` signal reactively inside the body instead.
    let mounted: RwSignal<Option<LibraryItem>> = RwSignal::new(None);
    Effect::new(move |_| {
        if let Some(item) = library.get() {
            let already = mounted
                .get_untracked()
                .is_some_and(|current| current.id == item.id);
            if !already {
                mounted.set(Some(item));
            }
        }
    });

    // The body mounts once per library id. Recreating it on
    // every refresh disposed child form state mid-interaction
    // and panicked async tasks reading disposed StoredValues;
    // live fields (header, membership, scope) read the
    // `library` signal reactively inside the body instead.
    let mounted: RwSignal<Option<LibraryItem>> = RwSignal::new(None);
    Effect::new(move |_| {
        if let Some(item) = library.get() {
            let already = mounted
                .get_untracked()
                .is_some_and(|current| current.id == item.id);
            if !already {
                mounted.set(Some(item));
            }
        }
    });

    let act: Callback<(String, LibraryAction)> =
        Callback::new(move |(id, action): (String, LibraryAction)| {
            if pending.get().is_some() {
                return;
            }
            pending.set(Some(id.clone()));
            error.set(None);
            notice.set(None);
            spawn_local(async move {
                match run_library_action(&id, action).await {
                    Ok(()) => {
                        if matches!(action, LibraryAction::Request) {
                            notice.set(Some(tr_now("libraries.request_sent")));
                        }
                        reload_key.update(|key| *key += 1);
                    }
                    Err(err) => error.set(Some(err)),
                }
                pending.set(None);
            });
        });

    view! {
        <section class="library-page" data-testid="library-page">
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <Show
                when=move || loading.get() && library.get().is_none()
                fallback=|| view! { <></> }
            >
                <p class="hint" role="status" data-testid="library-loading">
                    {move || tr("common.loading")}
                </p>
            </Show>
            {move || {
                mounted.get().map(|item| {
                    view! {
                        <LibraryHomeBody
                            library=item
                            library_signal=library
                            sections=sections
                            contributions=contributions
                            following=following
                            is_admin=is_admin
                            session_user_id=session_user_id
                            pending=pending
                            act=act
                            selected_section=selected_section
                            wall_reload=wall_reload
                            reload_key=reload_key
                        />
                    }
                })
            }}
        </section>
    }
}

/// The Library Home hierarchy (plan §5.4): identity, actions,
/// sections, content, wall, contributions, members, management.
/// Its own component so the page view type stays shallow.
#[component]
fn LibraryHomeBody(
    library: LibraryItem,
    library_signal: RwSignal<Option<LibraryItem>>,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    contributions: RwSignal<Vec<ContributionItem>>,
    following: RwSignal<bool>,
    is_admin: Signal<bool>,
    session_user_id: Signal<Option<String>>,
    pending: RwSignal<Option<String>>,
    #[prop(into)] act: Callback<(String, LibraryAction)>,
    selected_section: RwSignal<Option<String>>,
    wall_reload: RwSignal<u64>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let library_id = library.id.clone();
    let wall_path = format!("libraries/{library_id}/wall");
    // Management mounts when a scope first appears and then
    // stays mounted (form state survives refreshes); the exact
    // per-panel gates use the scope at mount time.
    let management_library: RwSignal<Option<LibraryItem>> = RwSignal::new(None);
    Effect::new(move |_| {
        if management_library.get_untracked().is_none()
            && let Some(item) = library_signal.get()
            && has_management_scope(&item, is_admin.get())
        {
            management_library.set(Some(item));
        }
    });
    view! {
        <LibraryHeader
            library_signal=library_signal
            following=following
            pending=pending
            act=act
        />

        <SectionsNav
            sections=sections
            selected_section=selected_section
            library_signal=library_signal
        />

        <ContentBrowser
            library=library.clone()
            library_signal=library_signal
            is_admin=is_admin
            session_user_id=session_user_id
            sections=sections
            selected_section=selected_section
            reload_key=reload_key
        />

        <section class="library-home-section" data-testid="library-wall-section">
            <h2>{move || tr("post.wall")}</h2>
            <Show
                when=move || {
                    library_signal
                        .get()
                        .is_some_and(|item| item.is_member)
                }
                fallback=|| view! { <></> }
            >
                <PostComposer
                    node_kind="library".to_string()
                    node_id=library_id.clone()
                    on_published=Callback::new(move |()| wall_reload.update(|n| *n += 1))
                />
            </Show>
            <WallList path=wall_path reload_key=wall_reload />
        </section>

        <ContributionsSection contributions=contributions library_id=library.id.clone() />

        <MembersSection
            library=library.clone()
            sections=sections
            reload_key=reload_key
        />

        {move || {
            management_library.get().map(|item| {
                view! {
                    <ManagementArea
                        library=item
                        is_admin=is_admin.get_untracked()
                        sections=sections
                        reload_key=reload_key
                    />
                }
            })
        }}
    }
}

/// Cover + identity + membership/follow/report actions.
/// Reads the library signal so counts/membership stay live
/// without recreating the whole Library Home body.
#[component]
fn LibraryHeader(
    library_signal: RwSignal<Option<LibraryItem>>,
    following: RwSignal<bool>,
    pending: RwSignal<Option<String>>,
    #[prop(into)] act: Callback<(String, LibraryAction)>,
) -> impl IntoView {
    view! {
        {move || {
            library_signal.get().map(|library| {
                view! {
                    <LibraryHeaderInner
                        library=library
                        following=following
                        pending=pending
                        act=act
                    />
                }
            })
        }}
    }
}

#[component]
fn LibraryHeaderInner(
    library: LibraryItem,
    following: RwSignal<bool>,
    pending: RwSignal<Option<String>>,
    #[prop(into)] act: Callback<(String, LibraryAction)>,
) -> impl IntoView {
    let cover_url = library.cover_url.clone();
    let visibility = library_visibility_label(&library.visibility);
    let policy = membership_policy_label(&library.membership_policy);
    let members = library.member_count.to_string();
    let sections = library.section_count.to_string();
    let content = library.content_count.to_string();
    let description = library.description.clone();
    let created_at = library.created_at;
    let follow_library_id = library.id.clone();
    view! {
        <header class="library-home-header" data-testid="library-header">
            {match cover_url {
                Some(url) => view! {
                    <img class="library-cover library-cover-large" src=url alt="" />
                }
                    .into_any(),
                None => view! {
                    <div
                        class="library-cover library-cover-large library-cover-placeholder"
                        aria-hidden="true"
                    >
                        <Icon kind="library" />
                    </div>
                }
                    .into_any(),
            }}
            <div class="page-header-row">
                <div class="page-header-title">
                    <span class="page-title-icon" aria-hidden="true">
                        <Icon kind="library" />
                    </span>
                    <div>
                        <h1 dir="auto">{library.name.clone()}</h1>
                        {(!description.is_empty()).then(|| {
                            view! {
                                <p class="page-subtitle" dir="auto">
                                    {description}
                                </p>
                            }
                        })}
                        <p class="library-meta">
                            <span class="feed-kind-chip">{visibility}</span>
                            {" "}
                            <span class="feed-kind-chip">{policy}</span>
                        </p>
                        <p class="library-meta" data-testid="library-meta">
                            {move || {
                                tr_params(
                                    "libraries.members_count",
                                    &[("count", members.as_str())],
                                )
                            }}
                            {" · "}
                            {move || {
                                tr_params(
                                    "libraries.sections_count",
                                    &[("count", sections.as_str())],
                                )
                            }}
                            {" · "}
                            {move || {
                                tr_params(
                                    "libraries.content_count",
                                    &[("count", content.as_str())],
                                )
                            }}
                            {(created_at > 0).then(|| {
                                view! {
                                    {" · "}
                                    <time title=format_datetime_ms(created_at)>
                                        {move || {
                                            tr_params(
                                                "libraries.created_date",
                                                &[(
                                                    "date",
                                                    format_relative_now_ms(created_at).as_str(),
                                                )],
                                            )
                                        }}
                                    </time>
                                }
                            })}
                        </p>
                        <p class="library-meta">
                            {match library.owner_avatar_url.clone() {
                                Some(url) => view! {
                                    <PersonIdentity user_id=library.owner_id.clone() name=library.owner_name.clone() avatar_url=url />
                                }.into_any(),
                                None => view! {
                                    <PersonIdentity user_id=library.owner_id.clone() name=library.owner_name.clone() />
                                }.into_any(),
                            }}
                            {" · "}
                            {move || tr_params("libraries.followers_count", &[("count", library.follower_count.to_string().as_str())])}
                        </p>
                        <p class="hint">{move || tr("libraries.follow_not_join")}</p>
                        <div class="row-actions">
                            <MembershipActions
                                library=library.clone()
                                pending=pending
                                act=act
                            />
                            {move || {
                                view! {
                                    <FollowButton
                                        target_kind="library"
                                        target_id=follow_library_id.clone()
                                        initial_following=following.get()
                                        test_id="library-follow-toggle"
                                        primary=true
                                        on_changed=Callback::new(
                                            move |is_following: bool| {
                                                following.set(is_following)
                                            },
                                        )
                                    />
                                }
                            }}
                            <ReportButton
                                target_kind="library".to_string()
                                target_id=library.id.clone()
                            />
                        </div>
                    </div>
                </div>
            </div>
        </header>
    }
}

/// Sections as navigation: All / each section / Unsectioned.
/// Selecting one filters the content browser server-side.
#[component]
fn SectionsNav(
    sections: RwSignal<Vec<LibrarySectionItem>>,
    selected_section: RwSignal<Option<String>>,
    library_signal: RwSignal<Option<LibraryItem>>,
) -> impl IntoView {
    view! {
        <nav
            class="library-home-section"
            data-testid="library-sections"
            aria-label=move || tr("libraries.sections")
        >
            <h2>{move || tr("libraries.sections")}</h2>
            <Show
                when=move || sections.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("libraries.sections_empty")}</p>
            </Show>
            <ul class="library-sections">
                <li>
                    <button
                        type="button"
                        class="section-pill"
                        class:section-pill-active=move || selected_section.get().is_none()
                        data-testid="section-all"
                        aria-pressed=move || selected_section.get().is_none().to_string()
                        on:click=move |_| selected_section.set(None)
                    >
                        {move || tr("libraries.all_content")}
                        {" ("}
                        {move || {
                            library_signal
                                .get()
                                .map(|item| item.content_count)
                                .unwrap_or_default()
                        }}
                        {")"}
                    </button>
                </li>
                {move || {
                    sections
                        .get()
                        .into_iter()
                        .map(|section| {
                            let section_id = section.id.clone();
                            let active_id = section_id.clone();
                            let pressed_id = section_id.clone();
                            let description = section.description.clone();
                            view! {
                                <li>
                                    <button
                                        type="button"
                                        class="section-pill"
                                        class:section-pill-active=move || {
                                            selected_section.get().as_deref()
                                                == Some(active_id.as_str())
                                        }
                                        data-testid="section-pill"
                                        aria-pressed=move || {
                                            (selected_section.get().as_deref()
                                                == Some(pressed_id.as_str()))
                                            .to_string()
                                        }
                                        title=description
                                        on:click=move |_| {
                                            selected_section
                                                .set(Some(section_id.clone()))
                                        }
                                    >
                                        <span dir="auto">{section.name.clone()}</span>
                                        {" ("}
                                        {section.content_count}
                                        {")"}
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
                <li>
                    <button
                        type="button"
                        class="section-pill"
                        class:section-pill-active=move || {
                            selected_section.get().as_deref() == Some("none")
                        }
                        data-testid="section-unsectioned"
                        aria-pressed=move || {
                            (selected_section.get().as_deref() == Some("none")).to_string()
                        }
                        on:click=move |_| {
                            selected_section.set(Some("none".to_string()))
                        }
                    >
                        {move || tr("libraries.unsectioned")}
                    </button>
                </li>
            </ul>
        </nav>
    }
}

/// Content browser: rich preview rows with navigation (reusing
/// `NodePreview`), a name filter over the loaded slice, remove
/// controls for authorized scopes, and the add-content picker
/// for members. Only references the caller can read are returned
/// by the server, so no metadata leaks here.
#[component]
fn ContentBrowser(
    library: LibraryItem,
    library_signal: RwSignal<Option<LibraryItem>>,
    is_admin: Signal<bool>,
    session_user_id: Signal<Option<String>>,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    selected_section: RwSignal<Option<String>>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let library_id = library.id.clone();
    let content: RwSignal<Vec<LibraryContentItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let name_filter: RwSignal<String> = RwSignal::new(String::new());
    let removing: RwSignal<Option<String>> = RwSignal::new(None);
    let library_for_picker = library.clone();

    let content_generation: Generation = Arc::new(AtomicU64::new(0));
    Effect::new(move |_| {
        let _ = reload_key.get();
        let filter = selected_section.get();
        loading.set(true);
        let generation = content_generation.clone();
        let mine = next_generation(&generation);
        let library_id = library_id.clone();
        spawn_local(async move {
            match list_library_content(&library_id, filter.as_deref()).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        error.set(None);
                        content.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            if is_current(&generation, mine) {
                loading.set(false);
            }
        });
    });

    let remove_library_id = library.id.clone();
    let remove: Callback<String> = Callback::new(move |reference_id: String| {
        if removing.get().is_some() {
            return;
        }
        removing.set(Some(reference_id.clone()));
        error.set(None);
        notice.set(None);
        let library_id = remove_library_id.clone();
        spawn_local(async move {
            match remove_library_content(&library_id, &reference_id).await {
                Ok(()) => {
                    notice.set(Some(tr_now("libraries.content_removed")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            removing.set(None);
        });
    });

    view! {
        <section class="library-home-section" data-testid="library-content">
            <h2>{move || tr("libraries.content")}</h2>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <label class="library-content-filter">
                <span class="visually-hidden">
                    {move || tr("libraries.content_search_placeholder")}
                </span>
                <input
                    type="search"
                    data-testid="library-content-search"
                    placeholder=move || tr("libraries.content_search_placeholder")
                    prop:value=move || name_filter.get()
                    on:input=move |ev| name_filter.set(event_target_value(&ev))
                />
            </label>
            <Show when=move || loading.get() fallback=|| view! { <></> }>
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show
                when=move || !loading.get() && content.get().is_empty()
                fallback=|| view! { <></> }
            >
                <div class="empty-state-card" data-testid="library-content-empty">
                    <Icon kind="library" />
                    <p>{move || tr("libraries.content_empty")}</p>
                </div>
            </Show>
            <div class="library-content-list">
                {move || {
                    let needle = name_filter.get().trim().to_lowercase();
                    let section_names: Vec<(String, String)> = sections
                        .get()
                        .into_iter()
                        .map(|section| (section.id, section.name))
                        .collect();
                    content
                        .get()
                        .into_iter()
                        .filter(|item| {
                            needle.is_empty()
                                || item.node_name.to_lowercase().contains(&needle)
                        })
                        .map(|item| {
                            let can_remove = session_user_id
                                .get()
                                .as_deref()
                                .is_some_and(|user_id| user_id == item.node_owner_id)
                                || library_signal.get().is_some_and(|current| {
                                    manages_scope(
                                        &current,
                                        is_admin.get(),
                                        item.section_id.as_deref(),
                                    )
                                });
                            let section_name = item.section_id.as_ref().and_then(|id| {
                                section_names
                                    .iter()
                                    .find(|(section_id, _)| section_id == id)
                                    .map(|(_, name)| name.clone())
                            });
                            view! {
                                <ContentRow
                                    item=item
                                    section_name=section_name
                                    can_remove=can_remove
                                    removing=removing
                                    remove=remove
                                />
                            }
                        })
                        .collect_view()
                }}
            </div>
            <Show
                when=move || {
                    is_admin.get()
                        || library_signal
                            .get()
                            .is_some_and(|item| item.is_member)
                }
                fallback=|| view! { <></> }
            >
                <AddContentPicker
                    library=library_for_picker.clone()
                    sections=sections
                    selected_section=selected_section
                    reload_key=reload_key
                />
            </Show>
        </section>
    }
}

/// One content reference as a rich preview row: type badge/icon,
/// name, localized sharing mode, section, added date, navigation
/// to the node's existing view, and an authorized remove control.
#[component]
fn ContentRow(
    item: LibraryContentItem,
    section_name: Option<String>,
    can_remove: bool,
    removing: RwSignal<Option<String>>,
    #[prop(into)] remove: Callback<String>,
) -> impl IntoView {
    let reference_id = StoredValue::new(item.id.clone());
    let node = NodeSummaryItem {
        kind: item.node_kind.clone(),
        id: item.node_id.clone(),
        name: item.node_name.clone(),
        sharing_mode: item.sharing_mode.clone(),
        category: None,
        size_bytes: None,
        ..Default::default()
    };
    let created_at = item.created_at;
    view! {
        <div class="library-content-row" data-testid="library-content-row">
            <NodePreview node=node />
            <span class="library-content-meta">
                {section_name.map(|name| {
                    view! {
                        <span class="feed-kind-chip" dir="auto">
                            {name}
                        </span>
                        {" "}
                    }
                })}
                {(created_at > 0).then(|| {
                    view! {
                        <span class="feed-meta">
                            <time title=format_datetime_ms(created_at)>
                                {format_relative_now_ms(created_at)}
                            </time>
                        </span>
                    }
                })}
            </span>
            <Show when=move || can_remove fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="library-content-remove"
                    disabled=move || removing.get().is_some()
                    on:click=move |_| remove.run(reference_id.get_value())
                >
                    {move || tr("libraries.remove_content")}
                </button>
            </Show>
        </div>
    }
}

/// Add-content picker: search the caller's own files/folders
/// (composer picker pattern, bounded scan) and reference the
/// chosen node into the library, optionally into a section.
/// Selected/Public rules are enforced by the server; a Private
/// node is rejected there and the localized error is shown.
#[component]
fn AddContentPicker(
    library: LibraryItem,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    selected_section: RwSignal<Option<String>>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let library_id = library.id.clone();
    let open: RwSignal<bool> = RwSignal::new(false);
    let query: RwSignal<String> = RwSignal::new(String::new());
    let results: RwSignal<Vec<FileItem>> = RwSignal::new(Vec::new());
    let picker_loading: RwSignal<bool> = RwSignal::new(false);
    let picker_error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let picker_truncated: RwSignal<bool> = RwSignal::new(false);
    let picker_generation: Generation = Arc::new(AtomicU64::new(0));
    let target_section: RwSignal<String> = RwSignal::new(String::new());
    let adding: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);

    // Default the target section to the section being browsed.
    Effect::new(move |_| match selected_section.get().as_deref() {
        Some(section_id) if section_id != "none" => target_section.set(section_id.to_string()),
        _ => target_section.set(String::new()),
    });

    let search_files: Callback<String> = Callback::new(move |query_value: String| {
        let generation = next_generation(&picker_generation);
        let picker_generation = picker_generation.clone();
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
                match crate::api::list_files_all(
                    None,
                    cursor.as_deref(),
                    Some("updated_at"),
                    Some("desc"),
                )
                .await
                {
                    Ok(page) => {
                        for item in page.items {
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
            if !is_current(&picker_generation, generation) {
                return;
            }
            found.truncate(PICKER_MAX_RESULTS);
            results.set(found);
            picker_truncated.set(truncated);
            picker_error.set(failure);
            picker_loading.set(false);
        });
    });

    let add: Callback<FileItem> = Callback::new(move |file: FileItem| {
        if adding.get().is_some() {
            return;
        }
        adding.set(Some(file.id.clone()));
        error.set(None);
        notice.set(None);
        let section = target_section.get();
        let section_id = (!section.is_empty()).then_some(section);
        let library_id = library_id.clone();
        spawn_local(async move {
            let node_kind = if file.is_folder() { "folder" } else { "file" };
            match add_library_content(&library_id, node_kind, &file.id, section_id.as_deref()).await
            {
                Ok(_) => {
                    notice.set(Some(tr_now("libraries.content_added")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            adding.set(None);
        });
    });

    view! {
        <div class="library-add-content" data-testid="library-add-content">
            <button
                type="button"
                class="btn"
                data-testid="library-add-content-toggle"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| {
                    let next = !open.get();
                    open.set(next);
                    if next {
                        search_files.run(query.get());
                    }
                }
            >
                {move || tr("libraries.add_content")}
            </button>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <Show when=move || open.get() fallback=|| view! { <></> }>
                <div class="composer-picker">
                    <p class="feed-meta">{move || tr("libraries.add_content_hint")}</p>
                    <label>
                        {move || tr("libraries.add_content_section")}
                        <select
                            data-testid="library-add-content-section"
                            prop:value=move || target_section.get()
                            on:change=move |ev| {
                                target_section.set(event_target_value(&ev))
                            }
                        >
                            <option value="">
                                {move || tr("libraries.unsectioned")}
                            </option>
                            {move || {
                                sections
                                    .get()
                                    .into_iter()
                                    .map(|section| {
                                        view! {
                                            <option value=section.id.clone()>
                                                {section.name.clone()}
                                            </option>
                                        }
                                    })
                                    .collect_view()
                            }}
                        </select>
                    </label>
                    <label>
                        {move || tr("libraries.add_content_search")}
                        <input
                            type="search"
                            data-testid="library-add-content-search"
                            placeholder=move || {
                                tr("libraries.add_content_search_placeholder")
                            }
                            prop:value=move || query.get()
                            on:input=move |ev| {
                                let value = event_target_value(&ev);
                                query.set(value.clone());
                                search_files.run(value);
                            }
                        />
                    </label>
                    <Show when=move || picker_loading.get() fallback=|| view! { <></> }>
                        <p class="hint" role="status">
                            {move || tr("common.loading")}
                        </p>
                    </Show>
                    <Show
                        when=move || picker_error.get().is_some()
                        fallback=|| view! { <></> }
                    >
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
                        {move || {
                            results
                                .get()
                                .into_iter()
                                .map(|file| {
                                    let candidate = file.clone();
                                    let is_folder = file.is_folder();
                                    view! {
                                        <li>
                                            <button
                                                type="button"
                                                class="composer-picker-item"
                                                data-testid="library-add-content-option"
                                                disabled=move || adding.get().is_some()
                                                on:click=move |_| {
                                                    add.run(candidate.clone())
                                                }
                                            >
                                                <Icon kind=if is_folder {
                                                    "folder"
                                                } else {
                                                    file_icon_kind(&file.name)
                                                } />
                                                <span dir="auto">{file.name.clone()}</span>
                                                <span class="feed-meta">
                                                    {if is_folder {
                                                        tr("search.type.folder")
                                                    } else {
                                                        format!(
                                                            "{} · {}",
                                                            file_type_badge(&file.name),
                                                            format_size(file.size_bytes),
                                                        )
                                                    }}
                                                </span>
                                            </button>
                                        </li>
                                    }
                                })
                                .collect_view()
                        }}
                    </ul>
                    <Show when=move || picker_truncated.get() fallback=|| view! { <></> }>
                        <p class="feed-meta">{move || tr("post.attach_truncated")}</p>
                    </Show>
                </div>
            </Show>
        </div>
    }
}

/// Contributions associated with the library (Phase UI-5):
/// shared cards linking to detail pages, plus the shared
/// create form with this library preset as the association.
/// Creating reloads the list from the server.
#[component]
fn ContributionsSection(
    contributions: RwSignal<Vec<ContributionItem>>,
    library_id: String,
) -> impl IntoView {
    let creating: RwSignal<bool> = RwSignal::new(false);
    let reload_id = library_id.clone();
    let reload: Callback<()> = Callback::new(move |()| {
        let id = reload_id.clone();
        spawn_local(async move {
            if let Ok(items) = fetch_contributions("library", &id).await {
                contributions.set(items);
            }
        });
    });
    view! {
        <section class="library-home-section" data-testid="library-contributions">
            <div class="content-section-header">
                <h2>{move || tr("libraries.contributions")}</h2>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="library-contribution-create-open"
                    aria-expanded=move || creating.get().to_string()
                    on:click=move |_| creating.update(|open| *open = !*open)
                >
                    {move || tr("contributions.create")}
                </button>
            </div>
            <Show when=move || creating.get() fallback=|| view! { <></> }>
                <ContributionForm
                    mode=ContributionFormMode::Create {
                        preset: Some((
                            "library".to_string(),
                            library_id.clone(),
                            String::new(),
                        )),
                    }
                    test_prefix="library-contribution-create"
                    on_saved=Callback::new(move |_: ContributionItem| {
                        creating.set(false);
                        reload.run(());
                    })
                    on_cancel=Callback::new(move |()| creating.set(false))
                />
            </Show>
            <Show
                when=move || contributions.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("libraries.contributions_empty")}</p>
            </Show>
            <div class="feed-list">
                <For
                    each=move || contributions.get()
                    key=|item| item.id.clone()
                    let:item
                >
                    <ContributionCard item=item />
                </For>
            </div>
        </section>
    }
}

/// Members list for everyone who can view the library, with
/// owner/responsible scope badges. Member removal lives in the
/// management area (owner/admin only).
#[component]
fn MembersSection(
    library: LibraryItem,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let library_id = StoredValue::new(library.id.clone());
    let members: RwSignal<Vec<LibraryMemberItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let members_generation: Generation = Arc::new(AtomicU64::new(0));
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if append && (loading.get() || next_token.get().is_none()) {
            return;
        }
        loading.set(true);
        let library_id = library_id.get_value();
        let generation = members_generation.clone();
        let mine = next_generation(&generation);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_library_members_page(&library_id, token.as_deref()).await {
                Ok(page) => {
                    if is_current(&generation, mine) {
                        error.set(None);
                        has_more.set(page.next_page_token.is_some());
                        next_token.set(page.next_page_token);
                        if append {
                            members.update(|cur| {
                                for item in page.items {
                                    if !cur.iter().any(|seen| seen.user_id == item.user_id) {
                                        cur.push(item);
                                    }
                                }
                            });
                        } else {
                            members.set(page.items);
                        }
                        has_items.set(!members.get().is_empty());
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            if is_current(&generation, mine) {
                loading.set(false);
            }
        });
    });
    Effect::new(move |_| {
        let _ = reload_key.get();
        load.run(false);
    });
    view! {
        <section class="library-home-section" data-testid="library-members">
            <h2>{move || tr("libraries.members")}</h2>
            <ErrorBanner error=error />
            <Show
                when=move || loading.get() && members.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show
                when=move || !loading.get() && members.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("libraries.members_empty")}</p>
            </Show>
            <ul class="library-member-list">
                {move || {
                    let section_names: Vec<(String, String)> = sections
                        .get()
                        .into_iter()
                        .map(|section| (section.id, section.name))
                        .collect();
                    members
                        .get()
                        .into_iter()
                        .map(|member| {
                            let scope_names: Vec<String> = member
                                .responsible_section_ids
                                .iter()
                                .filter_map(|id| {
                                    section_names
                                        .iter()
                                        .find(|(section_id, _)| section_id == id)
                                        .map(|(_, name)| name.clone())
                                })
                                .collect();
                            view! {
                                <MemberRow member=member scope_names=scope_names />
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <crate::components::states::LoadMore
                has_more=has_more loading=loading has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="library-members-load-more"
            />
        </section>
    }
}

/// One member row: identity, role/scope badges, joined date.
#[component]
fn MemberRow(member: LibraryMemberItem, scope_names: Vec<String>) -> impl IntoView {
    let joined_at = member.joined_at;
    view! {
        <li class="library-member-row" data-testid="library-member">
            {match member.avatar_url.clone() {
                Some(url) => view! {
                    <PersonIdentity user_id=member.user_id.clone() name=member.display_name.clone() avatar_url=url />
                }.into_any(),
                None => view! {
                    <PersonIdentity user_id=member.user_id.clone() name=member.display_name.clone() />
                }.into_any(),
            }}
            {member.is_owner.then(|| {
                view! {
                    <span class="feed-kind-chip">{move || tr("libraries.owner")}</span>
                }
            })}
            {member.is_responsible_whole.then(|| {
                view! {
                    <span class="feed-kind-chip">
                        {move || tr("libraries.responsible")}
                    </span>
                }
            })}
            {scope_names
                .into_iter()
                .map(|name| {
                    view! {
                        <span class="feed-kind-chip" dir="auto">
                            {tr_params(
                                "libraries.responsible_for",
                                &[("section", name.as_str())],
                            )}
                        </span>
                    }
                })
                .collect_view()}
            {(joined_at > 0).then(|| {
                view! {
                    <span class="feed-meta">
                        <time title=format_datetime_ms(joined_at)>
                            {move || {
                                tr_params(
                                    "libraries.joined",
                                    &[(
                                        "date",
                                        format_relative_now_ms(joined_at).as_str(),
                                    )],
                                )
                            }}
                        </time>
                    </span>
                }
            })}
        </li>
    }
}

// ---------------------------------------------------------------------------
// Management area (separated from public content; authorized scopes only)
// ---------------------------------------------------------------------------

/// Management controls, visually separated from the public
/// Library Home. Rendered only when the caller holds a
/// management scope; each panel further gates its controls to
/// the exact backend rule (owner/admin vs whole-library
/// responsible vs section responsible).
#[component]
fn ManagementArea(
    library: LibraryItem,
    is_admin: bool,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let whole = manages_whole(&library, is_admin);
    let owner_or_admin = is_admin || library.is_owner;
    let library_sections = library.clone();
    let library_requests = library.clone();
    let library_responsibilities = library.clone();
    let library_members = library.clone();
    let library_settings = library.clone();
    view! {
        <section class="library-manage" data-testid="library-manage">
            <h2>{move || tr("libraries.management")}</h2>
            <p class="feed-meta">{move || tr("libraries.management_hint")}</p>
            <SectionsManager
                library=library_sections
                is_admin=is_admin
                sections=sections
                reload_key=reload_key
            />
            <Show when=move || whole fallback=|| view! { <></> }>
                <RequestsInvitationsManager
                    library=library_requests.clone()
                    reload_key=reload_key
                />
            </Show>
            <Show when=move || owner_or_admin fallback=|| view! { <></> }>
                <ResponsibilitiesManager
                    library=library_responsibilities.clone()
                    sections=sections
                    reload_key=reload_key
                />
                <MembersManager library=library_members.clone() reload_key=reload_key />
                <LibrarySettingsManager
                    library=library_settings.clone()
                    reload_key=reload_key
                />
            </Show>
        </section>
    }
}

/// Section management: create (whole-library managers), rename
/// (whole or that section's responsible), delete (whole only;
/// references become unsectioned).
#[component]
fn SectionsManager(
    library: LibraryItem,
    is_admin: bool,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let library_id = StoredValue::new(library.id.clone());
    let whole = manages_whole(&library, is_admin);
    let new_name: RwSignal<String> = RwSignal::new(String::new());
    let new_description: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    // Inline rename state, keyed by section id.
    let editing: RwSignal<Option<String>> = RwSignal::new(None);
    let edit_name: RwSignal<String> = RwSignal::new(String::new());
    let edit_description: RwSignal<String> = RwSignal::new(String::new());
    let confirming_delete: RwSignal<Option<String>> = RwSignal::new(None);

    let create = move |_| {
        if new_name.get().trim().is_empty() || pending.get().is_some() {
            return;
        }
        pending.set(Some("create-section".to_string()));
        error.set(None);
        notice.set(None);
        let name = new_name.get().trim().to_string();
        let description = new_description.get().trim().to_string();
        let library_id = library_id.get_value();
        spawn_local(async move {
            match create_library_section(&library_id, &name, &description).await {
                Ok(_) => {
                    new_name.set(String::new());
                    new_description.set(String::new());
                    notice.set(Some(tr_now("libraries.section_created")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };
    let rename: Callback<String> = Callback::new(move |section_id: String| {
        if edit_name.get().trim().is_empty() || pending.get().is_some() {
            return;
        }
        pending.set(Some(section_id.clone()));
        error.set(None);
        notice.set(None);
        let name = edit_name.get().trim().to_string();
        let description = edit_description.get().trim().to_string();
        let library_id = library_id.get_value();
        spawn_local(async move {
            match update_library_section(&library_id, &section_id, &name, &description).await {
                Ok(_) => {
                    editing.set(None);
                    notice.set(Some(tr_now("libraries.section_saved")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });
    let delete: Callback<String> = Callback::new(move |section_id: String| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some(section_id.clone()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match delete_library_section(&library_id, &section_id).await {
                Ok(()) => {
                    confirming_delete.set(None);
                    notice.set(Some(tr_now("libraries.section_deleted")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });

    view! {
        <div class="library-manage-panel" data-testid="sections-manager">
            <h3>{move || tr("libraries.manage_sections")}</h3>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <ul class="library-manage-list">
                {move || {
                    sections
                        .get()
                        .into_iter()
                        .map(|section| {
                            let can_rename = manages_scope(
                                &library,
                                is_admin,
                                Some(section.id.as_str()),
                            );
                            view! {
                                <SectionManageRow
                                    section=section
                                    can_rename=can_rename
                                    can_delete=whole
                                    pending=pending
                                    editing=editing
                                    edit_name=edit_name
                                    edit_description=edit_description
                                    confirming_delete=confirming_delete
                                    rename=rename
                                    delete=delete
                                />
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <Show when=move || whole fallback=|| view! { <></> }>
                <div class="library-create">
                    <input
                        type="text"
                        data-testid="section-new-name"
                        maxlength="100"
                        aria-label=move || tr("libraries.section_name_placeholder")
                        placeholder=move || tr("libraries.section_name_placeholder")
                        prop:value=move || new_name.get()
                        on:input=move |ev| new_name.set(event_target_value(&ev))
                    />
                    <input
                        type="text"
                        data-testid="section-new-description"
                        aria-label=move || {
                            tr("libraries.section_description_placeholder")
                        }
                        placeholder=move || {
                            tr("libraries.section_description_placeholder")
                        }
                        prop:value=move || new_description.get()
                        on:input=move |ev| {
                            new_description.set(event_target_value(&ev))
                        }
                    />
                    <button
                        type="button"
                        class="btn btn-primary"
                        data-testid="section-create"
                        disabled=move || {
                            pending.get().is_some() || new_name.get().trim().is_empty()
                        }
                        on:click=create
                    >
                        {move || tr("libraries.create_section")}
                    </button>
                </div>
            </Show>
        </div>
    }
}

/// One section in the management list, with inline rename and
/// confirmed delete.
#[component]
fn SectionManageRow(
    section: LibrarySectionItem,
    can_rename: bool,
    can_delete: bool,
    pending: RwSignal<Option<String>>,
    editing: RwSignal<Option<String>>,
    edit_name: RwSignal<String>,
    edit_description: RwSignal<String>,
    confirming_delete: RwSignal<Option<String>>,
    #[prop(into)] rename: Callback<String>,
    #[prop(into)] delete: Callback<String>,
) -> impl IntoView {
    // StoredValue (Copy) so Show children/fallback closures
    // stay Fn; read at click time, never inside async tasks.
    let section_id = StoredValue::new(section.id.clone());
    let section_name = StoredValue::new(section.name.clone());
    let section_description = StoredValue::new(section.description.clone());
    let is_editing = move || editing.get().as_deref() == Some(section_id.get_value().as_str());
    let is_confirming =
        move || confirming_delete.get().as_deref() == Some(section_id.get_value().as_str());
    view! {
        <li class="library-manage-row" data-testid="section-manage-row">
            <Show
                when=move || !is_editing()
                fallback=move || {
                    view! {
                        <span class="library-create">
                            <input
                                type="text"
                                data-testid="section-edit-name"
                                maxlength="100"
                                aria-label=move || {
                                    tr("libraries.section_name_placeholder")
                                }
                                prop:value=move || edit_name.get()
                                on:input=move |ev| {
                                    edit_name.set(event_target_value(&ev))
                                }
                            />
                            <input
                                type="text"
                                data-testid="section-edit-description"
                                aria-label=move || {
                                    tr("libraries.section_description_placeholder")
                                }
                                prop:value=move || edit_description.get()
                                on:input=move |ev| {
                                    edit_description.set(event_target_value(&ev))
                                }
                            />
                            <button
                                type="button"
                                class="btn btn-primary btn-small"
                                data-testid="section-edit-save"
                                disabled=move || {
                                    pending.get().is_some()
                                        || edit_name.get().trim().is_empty()
                                }
                                on:click=move |_| rename.run(section_id.get_value())
                            >
                                {move || tr("common.save")}
                            </button>
                            <button
                                type="button"
                                class="btn btn-small"
                                disabled=move || pending.get().is_some()
                                on:click=move |_| editing.set(None)
                            >
                                {move || tr("common.cancel")}
                            </button>
                        </span>
                    }
                }
            >
                <span dir="auto">
                    <strong>{section.name.clone()}</strong>
                    {(!section.description.is_empty()).then(|| {
                        view! {
                            {" · "}
                            <span class="feed-meta" dir="auto">
                                {section.description.clone()}
                            </span>
                        }
                    })}
                    {" ("}
                    {section.content_count}
                    {")"}
                </span>
                <span class="row-actions">
                    <Show when=move || can_rename fallback=|| view! { <></> }>
                        <button
                            type="button"
                            class="btn btn-small"
                            data-testid="section-rename"
                            disabled=move || pending.get().is_some()
                            on:click=move |_| {
                                edit_name.set(section_name.get_value());
                                edit_description.set(section_description.get_value());
                                editing.set(Some(section_id.get_value()));
                            }
                        >
                            {move || tr("libraries.rename_section")}
                        </button>
                    </Show>
                    <Show when=move || can_delete fallback=|| view! { <></> }>
                        <Show
                            when=move || !is_confirming()
                            fallback=move || {
                                view! {
                                    <span class="feed-meta">
                                        {move || tr("libraries.delete_section_confirm")}
                                    </span>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        data-testid="section-delete-confirm"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            delete.run(section_id.get_value())
                                        }
                                    >
                                        {move || tr("common.delete")}
                                    </button>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| confirming_delete.set(None)
                                    >
                                        {move || tr("common.cancel")}
                                    </button>
                                }
                            }
                        >
                            <button
                                type="button"
                                class="btn btn-small"
                                data-testid="section-delete"
                                disabled=move || pending.get().is_some()
                                on:click=move |_| {
                                    confirming_delete.set(Some(section_id.get_value()))
                                }
                            >
                                {move || tr("libraries.delete_section")}
                            </button>
                        </Show>
                    </Show>
                </span>
            </Show>
        </li>
    }
}

/// Join requests + invitations management (whole-library
/// managers): decide requests, invite by email, revoke pending
/// invitations.
#[component]
fn RequestsInvitationsManager(library: LibraryItem, reload_key: RwSignal<u64>) -> impl IntoView {
    let library_id = StoredValue::new(library.id.clone());
    let requests: RwSignal<Vec<JoinRequestItem>> = RwSignal::new(Vec::new());
    let invitations: RwSignal<Vec<InvitationItem>> = RwSignal::new(Vec::new());
    let invite_email: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);

    let requests_generation: Generation = Arc::new(AtomicU64::new(0));
    Effect::new(move |_| {
        let _ = reload_key.get();
        let library_id = library_id.get_value();
        let generation = requests_generation.clone();
        let mine = next_generation(&generation);
        spawn_local(async move {
            match list_join_requests(&library_id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        requests.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            match list_library_invitations(&library_id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        invitations.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
        });
    });

    let decide: Callback<(String, bool)> =
        Callback::new(move |(request_id, approve): (String, bool)| {
            if pending.get().is_some() {
                return;
            }
            pending.set(Some(request_id.clone()));
            error.set(None);
            notice.set(None);
            let library_id = library_id.get_value();
            spawn_local(async move {
                match decide_join_request(&library_id, &request_id, approve).await {
                    Ok(()) => {
                        notice.set(Some(tr_now(if approve {
                            "libraries.request_approved"
                        } else {
                            "libraries.request_rejected"
                        })));
                        reload_key.update(|key| *key += 1);
                    }
                    Err(err) => error.set(Some(err)),
                }
                pending.set(None);
            });
        });
    let revoke: Callback<String> = Callback::new(move |invitation_id: String| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some(invitation_id.clone()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match revoke_library_invitation(&library_id, &invitation_id).await {
                Ok(()) => {
                    notice.set(Some(tr_now("libraries.invitation_revoked")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });
    let invite = move |_| {
        let email = invite_email.get();
        if !email.contains('@') || pending.get().is_some() {
            return;
        }
        pending.set(Some("invite".to_string()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match lookup_user_by_email(email.trim()).await {
                Ok(user) => match invite_member(&library_id, &user.id).await {
                    Ok(_) => {
                        invite_email.set(String::new());
                        notice.set(Some(tr_now("libraries.invite_sent")));
                        reload_key.update(|key| *key += 1);
                    }
                    Err(err) => error.set(Some(err)),
                },
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };

    view! {
        <div class="library-manage-panel" data-testid="requests-manager">
            <h3>{move || tr("libraries.join_requests")}</h3>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <Show
                when=move || requests.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("libraries.join_requests_empty")}</p>
            </Show>
            {move || {
                requests
                    .get()
                    .into_iter()
                    .map(|request| {
                        let approve_id = request.id.clone();
                        let reject_id = request.id.clone();
                        view! {
                            <div class="feed-rail-row" data-testid="join-request-row">
                                <PersonIdentity
                                    user_id=request.user_id.clone()
                                    name=request.display_name.clone()
                                />
                                {(!request.message.is_empty()).then(|| {
                                    view! {
                                        <span class="feed-meta" dir="auto">
                                            {request.message.clone()}
                                        </span>
                                    }
                                })}
                                <button
                                    type="button"
                                    class="btn btn-primary btn-small"
                                    data-testid="join-request-approve"
                                    disabled=move || pending.get().is_some()
                                    on:click=move |_| {
                                        decide.run((approve_id.clone(), true))
                                    }
                                >
                                    {move || tr("libraries.approve")}
                                </button>
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    data-testid="join-request-reject"
                                    disabled=move || pending.get().is_some()
                                    on:click=move |_| {
                                        decide.run((reject_id.clone(), false))
                                    }
                                >
                                    {move || tr("libraries.reject")}
                                </button>
                            </div>
                        }
                    })
                    .collect_view()
            }}

            <h3>{move || tr("libraries.invitations")}</h3>
            <Show
                when=move || invitations.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("libraries.invitations_empty")}</p>
            </Show>
            {move || {
                invitations
                    .get()
                    .into_iter()
                    .map(|invitation| {
                        let invitation_id = invitation.id.clone();
                        view! {
                            <div class="feed-rail-row" data-testid="invitation-row">
                                <PersonIdentity
                                    user_id=invitation.user_id.clone()
                                    name=invitation.display_name.clone()
                                />
                                <span class="feed-meta">
                                    {move || tr("libraries.invitation_pending")}
                                </span>
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    data-testid="invitation-revoke"
                                    disabled=move || pending.get().is_some()
                                    on:click=move |_| revoke.run(invitation_id.clone())
                                >
                                    {move || tr("libraries.revoke_invitation")}
                                </button>
                            </div>
                        }
                    })
                    .collect_view()
            }}
            <div class="library-create">
                <input
                    type="email"
                    data-testid="library-invite-email"
                    aria-label=move || tr("libraries.invite_email_placeholder")
                    placeholder=move || tr("libraries.invite_email_placeholder")
                    prop:value=move || invite_email.get()
                    on:input=move |ev| invite_email.set(event_target_value(&ev))
                />
                <button
                    type="button"
                    class="btn"
                    data-testid="library-invite"
                    disabled=move || {
                        pending.get().is_some() || !invite_email.get().contains('@')
                    }
                    on:click=invite
                >
                    {move || tr("libraries.invite_member")}
                </button>
            </div>
        </div>
    }
}

/// Responsibilities management (owner/admin): assign a member
/// (or any user, who becomes a member) to the whole library or
/// one section; remove assignments.
#[component]
fn ResponsibilitiesManager(
    library: LibraryItem,
    sections: RwSignal<Vec<LibrarySectionItem>>,
    reload_key: RwSignal<u64>,
) -> impl IntoView {
    let library_id = StoredValue::new(library.id.clone());
    let responsibilities: RwSignal<Vec<ResponsibilityItem>> = RwSignal::new(Vec::new());
    let members: RwSignal<Vec<LibraryMemberItem>> = RwSignal::new(Vec::new());
    let assign_user: RwSignal<String> = RwSignal::new(String::new());
    let assign_section: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);

    let responsibilities_generation: Generation = Arc::new(AtomicU64::new(0));
    Effect::new(move |_| {
        let _ = reload_key.get();
        let library_id = library_id.get_value();
        let generation = responsibilities_generation.clone();
        let mine = next_generation(&generation);
        spawn_local(async move {
            match list_responsibilities(&library_id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        responsibilities.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
            match list_library_members(&library_id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        members.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
        });
    });

    let assign = move |_| {
        let user_id = assign_user.get();
        if user_id.is_empty() || pending.get().is_some() {
            return;
        }
        pending.set(Some("assign".to_string()));
        error.set(None);
        notice.set(None);
        let section = assign_section.get();
        let section_id = (!section.is_empty()).then_some(section);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match assign_responsible(&library_id, &user_id, section_id.as_deref()).await {
                Ok(_) => {
                    notice.set(Some(tr_now("libraries.responsible_assigned")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };
    let remove: Callback<String> = Callback::new(move |responsibility_id: String| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some(responsibility_id.clone()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match remove_responsible(&library_id, &responsibility_id).await {
                Ok(()) => {
                    notice.set(Some(tr_now("libraries.responsible_removed")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });

    view! {
        <div class="library-manage-panel" data-testid="responsibilities-manager">
            <h3>{move || tr("libraries.responsibilities")}</h3>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <Show
                when=move || responsibilities.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("libraries.responsibilities_empty")}</p>
            </Show>
            {move || {
                let member_names: Vec<(String, String)> = members
                    .get()
                    .into_iter()
                    .map(|member| (member.user_id, member.display_name))
                    .collect();
                let section_names: Vec<(String, String)> = sections
                    .get()
                    .into_iter()
                    .map(|section| (section.id, section.name))
                    .collect();
                responsibilities
                    .get()
                    .into_iter()
                    .map(|responsibility| {
                        let responsibility_id = responsibility.id.clone();
                        let user_name = member_names
                            .iter()
                            .find(|(user_id, _)| user_id == &responsibility.user_id)
                            .map(|(_, name)| name.clone())
                            .unwrap_or_else(|| responsibility.user_id.clone());
                        let scope_label = match &responsibility.section_id {
                            None => tr("libraries.responsible_whole"),
                            Some(section_id) => {
                                let section_name = section_names
                                    .iter()
                                    .find(|(id, _)| id == section_id)
                                    .map(|(_, name)| name.clone())
                                    .unwrap_or_else(|| section_id.clone());
                                tr_params(
                                    "libraries.responsible_for",
                                    &[("section", section_name.as_str())],
                                )
                            }
                        };
                        view! {
                            <div
                                class="feed-rail-row"
                                data-testid="responsibility-row"
                            >
                                <PersonIdentity
                                    user_id=responsibility.user_id.clone()
                                    name=user_name
                                />
                                <span class="feed-kind-chip" dir="auto">
                                    {scope_label}
                                </span>
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    data-testid="responsibility-remove"
                                    disabled=move || pending.get().is_some()
                                    on:click=move |_| {
                                        remove.run(responsibility_id.clone())
                                    }
                                >
                                    {move || tr("libraries.remove_responsible")}
                                </button>
                            </div>
                        }
                    })
                    .collect_view()
            }}
            <div class="library-create">
                <label>
                    {move || tr("libraries.assign_responsible_member")}
                    <select
                        data-testid="responsible-assign-user"
                        prop:value=move || assign_user.get()
                        on:change=move |ev| {
                            assign_user.set(event_target_value(&ev))
                        }
                    >
                        <option value="">
                            {move || tr("libraries.assign_responsible_member")}
                        </option>
                        {move || {
                            members
                                .get()
                                .into_iter()
                                .filter(|member| !member.is_owner)
                                .map(|member| {
                                    view! {
                                        <option value=member.user_id.clone()>
                                            {member.display_name.clone()}
                                        </option>
                                    }
                                })
                                .collect_view()
                        }}
                    </select>
                </label>
                <label>
                    {move || tr("libraries.assign_responsible_scope")}
                    <select
                        data-testid="responsible-assign-section"
                        prop:value=move || assign_section.get()
                        on:change=move |ev| {
                            assign_section.set(event_target_value(&ev))
                        }
                    >
                        <option value="">
                            {move || tr("libraries.responsible_whole")}
                        </option>
                        {move || {
                            sections
                                .get()
                                .into_iter()
                                .map(|section| {
                                    view! {
                                        <option value=section.id.clone()>
                                            {section.name.clone()}
                                        </option>
                                    }
                                })
                                .collect_view()
                        }}
                    </select>
                </label>
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="responsible-assign"
                    disabled=move || {
                        pending.get().is_some() || assign_user.get().is_empty()
                    }
                    on:click=assign
                >
                    {move || tr("libraries.assign_responsible")}
                </button>
            </div>
        </div>
    }
}

/// Member removal (owner/admin; the owner cannot be removed).
#[component]
fn MembersManager(library: LibraryItem, reload_key: RwSignal<u64>) -> impl IntoView {
    let library_id = StoredValue::new(library.id.clone());
    let members: RwSignal<Vec<LibraryMemberItem>> = RwSignal::new(Vec::new());
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let confirming: RwSignal<Option<String>> = RwSignal::new(None);

    let members_generation: Generation = Arc::new(AtomicU64::new(0));
    Effect::new(move |_| {
        let _ = reload_key.get();
        let library_id = library_id.get_value();
        let generation = members_generation.clone();
        let mine = next_generation(&generation);
        spawn_local(async move {
            match list_library_members(&library_id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        members.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
        });
    });
    let remove: Callback<String> = Callback::new(move |user_id: String| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some(user_id.clone()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match remove_library_member(&library_id, &user_id).await {
                Ok(()) => {
                    confirming.set(None);
                    notice.set(Some(tr_now("libraries.member_removed")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    });

    view! {
        <div class="library-manage-panel" data-testid="members-manager">
            <h3>{move || tr("libraries.manage_members")}</h3>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            {move || {
                members
                    .get()
                    .into_iter()
                    .filter(|member| !member.is_owner)
                    .map(|member| {
                        let user_id = StoredValue::new(member.user_id.clone());
                        let is_confirming = move || {
                            confirming.get().as_deref()
                                == Some(user_id.get_value().as_str())
                        };
                        view! {
                            <div class="feed-rail-row" data-testid="member-manage-row">
                                <PersonIdentity
                                    user_id=member.user_id.clone()
                                    name=member.display_name.clone()
                                />
                                <Show
                                    when=move || !is_confirming()
                                    fallback=move || {
                                        view! {
                                            <span class="feed-meta">
                                                {move || {
                                                    tr("libraries.remove_member_confirm")
                                                }}
                                            </span>
                                            <button
                                                type="button"
                                                class="btn btn-small"
                                                data-testid="member-remove-confirm"
                                                disabled=move || pending.get().is_some()
                                                on:click=move |_| {
                                                    remove.run(user_id.get_value())
                                                }
                                            >
                                                {move || tr("libraries.remove_member")}
                                            </button>
                                            <button
                                                type="button"
                                                class="btn btn-small"
                                                disabled=move || pending.get().is_some()
                                                on:click=move |_| confirming.set(None)
                                            >
                                                {move || tr("common.cancel")}
                                            </button>
                                        }
                                    }
                                >
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        data-testid="member-remove"
                                        disabled=move || pending.get().is_some()
                                        on:click=move |_| {
                                            confirming.set(Some(user_id.get_value()))
                                        }
                                    >
                                        {move || tr("libraries.remove_member")}
                                    </button>
                                </Show>
                            </div>
                        }
                    })
                    .collect_view()
            }}
        </div>
    }
}

/// Library settings (owner/admin): rename, description,
/// visibility, membership policy, cover upload/delete, ownership
/// transfer, and library deletion. Deleting a library never
/// deletes referenced originals.
#[component]
fn LibrarySettingsManager(library: LibraryItem, reload_key: RwSignal<u64>) -> impl IntoView {
    let navigate = use_navigate();
    let library_id = StoredValue::new(library.id.clone());
    let has_cover = library.cover_url.is_some();
    let name: RwSignal<String> = RwSignal::new(library.name.clone());
    let description: RwSignal<String> = RwSignal::new(library.description.clone());
    let visibility: RwSignal<String> = RwSignal::new(library.visibility.clone());
    let policy: RwSignal<String> = RwSignal::new(library.membership_policy.clone());
    let members: RwSignal<Vec<LibraryMemberItem>> = RwSignal::new(Vec::new());
    let transfer_target: RwSignal<String> = RwSignal::new(String::new());
    let confirming_transfer: RwSignal<bool> = RwSignal::new(false);
    let confirming_delete: RwSignal<bool> = RwSignal::new(false);
    let pending: RwSignal<Option<String>> = RwSignal::new(None);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let notice: RwSignal<Option<String>> = RwSignal::new(None);
    let cover_input: NodeRef<leptos::html::Input> = NodeRef::new();

    let members_generation: Generation = Arc::new(AtomicU64::new(0));
    Effect::new(move |_| {
        let _ = reload_key.get();
        let library_id = library_id.get_value();
        let generation = members_generation.clone();
        let mine = next_generation(&generation);
        spawn_local(async move {
            match list_library_members(&library_id).await {
                Ok(items) => {
                    if is_current(&generation, mine) {
                        members.set(items);
                    }
                }
                Err(err) => {
                    if is_current(&generation, mine) {
                        error.set(Some(err));
                    }
                }
            }
        });
    });

    let save = move |_| {
        if name.get().trim().is_empty() || pending.get().is_some() {
            return;
        }
        pending.set(Some("settings".to_string()));
        error.set(None);
        notice.set(None);
        let (name, description, visibility, policy) = (
            name.get().trim().to_string(),
            description.get().trim().to_string(),
            visibility.get(),
            policy.get(),
        );
        let library_id = library_id.get_value();
        spawn_local(async move {
            match update_library(&library_id, &name, &description, &visibility, &policy).await {
                Ok(_) => {
                    notice.set(Some(tr_now("libraries.settings_saved")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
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
        if pending.get().is_some() {
            return;
        }
        pending.set(Some("cover".to_string()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match upload_library_cover(&library_id, &file).await {
                Ok(_) => {
                    notice.set(Some(tr_now("libraries.cover_saved")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };
    let cover_delete = move |_| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some("cover".to_string()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match delete_library_cover(&library_id).await {
                Ok(()) => {
                    notice.set(Some(tr_now("libraries.cover_removed")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };
    let transfer = move |_| {
        let target = transfer_target.get();
        if target.is_empty() || pending.get().is_some() {
            return;
        }
        pending.set(Some("transfer".to_string()));
        error.set(None);
        notice.set(None);
        let library_id = library_id.get_value();
        spawn_local(async move {
            match transfer_ownership(&library_id, &target).await {
                Ok(_) => {
                    confirming_transfer.set(false);
                    notice.set(Some(tr_now("libraries.ownership_transferred")));
                    reload_key.update(|key| *key += 1);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(None);
        });
    };
    let delete: Callback<()> = Callback::new(move |()| {
        if pending.get().is_some() {
            return;
        }
        pending.set(Some("delete-library".to_string()));
        error.set(None);
        let navigate = navigate.clone();
        let library_id = library_id.get_value();
        spawn_local(async move {
            match delete_library(&library_id).await {
                Ok(()) => navigate("/libraries", Default::default()),
                Err(err) => {
                    error.set(Some(err));
                    pending.set(None);
                }
            }
        });
    });

    view! {
        <div class="library-manage-panel" data-testid="library-settings-manager">
            <h3>{move || tr("libraries.settings")}</h3>
            <ErrorBanner error=error />
            <NoticeBanner notice=notice />
            <div class="library-create">
                <input
                    type="text"
                    data-testid="library-settings-name"
                    maxlength="100"
                    aria-label=move || tr("libraries.name_placeholder")
                    placeholder=move || tr("libraries.name_placeholder")
                    prop:value=move || name.get()
                    on:input=move |ev| name.set(event_target_value(&ev))
                />
                <input
                    type="text"
                    data-testid="library-settings-description"
                    aria-label=move || tr("libraries.description_placeholder")
                    placeholder=move || tr("libraries.description_placeholder")
                    prop:value=move || description.get()
                    on:input=move |ev| description.set(event_target_value(&ev))
                />
            </div>
            <div class="library-create">
                <label>
                    {move || tr("libraries.visibility")}
                    <select
                        data-testid="library-settings-visibility"
                        prop:value=move || visibility.get()
                        on:change=move |ev| visibility.set(event_target_value(&ev))
                    >
                        <option value="public">
                            {move || tr("libraries.visibility_public")}
                        </option>
                        <option value="members">
                            {move || tr("libraries.visibility_members")}
                        </option>
                    </select>
                </label>
                <label>
                    {move || tr("libraries.membership_policy")}
                    <select
                        data-testid="library-settings-policy"
                        prop:value=move || policy.get()
                        on:change=move |ev| policy.set(event_target_value(&ev))
                    >
                        <option value="open">{move || tr("libraries.policy_open")}</option>
                        <option value="approval">
                            {move || tr("libraries.policy_approval")}
                        </option>
                        <option value="invitation">
                            {move || tr("libraries.policy_invitation")}
                        </option>
                    </select>
                </label>
                <button
                    type="button"
                    class="btn btn-primary"
                    data-testid="library-settings-save"
                    disabled=move || {
                        pending.get().is_some() || name.get().trim().is_empty()
                    }
                    on:click=save
                >
                    {move || tr("common.save")}
                </button>
            </div>
            <div class="library-create">
                <label class="btn">
                    {move || tr("libraries.upload_cover")}
                    <input
                        type="file"
                        accept="image/*"
                        hidden=true
                        data-testid="library-cover-input"
                        node_ref=cover_input
                        on:change=cover_change
                    />
                </label>
                <Show when=move || has_cover fallback=|| view! { <></> }>
                    <button
                        type="button"
                        class="btn"
                        data-testid="library-cover-delete"
                        disabled=move || pending.get().is_some()
                        on:click=cover_delete
                    >
                        {move || tr("libraries.delete_cover")}
                    </button>
                </Show>
            </div>
            <div class="library-create">
                <select
                    data-testid="library-transfer-target"
                    aria-label=move || tr("libraries.transfer_ownership")
                    prop:value=move || transfer_target.get()
                    on:change=move |ev| transfer_target.set(event_target_value(&ev))
                >
                    <option value="">{move || tr("libraries.transfer_ownership")}</option>
                    {move || {
                        members
                            .get()
                            .into_iter()
                            .filter(|member| !member.is_owner)
                            .map(|member| {
                                view! {
                                    <option value=member.user_id.clone()>
                                        {member.display_name.clone()}
                                    </option>
                                }
                            })
                            .collect_view()
                    }}
                </select>
                <Show
                    when=move || !confirming_transfer.get()
                    fallback=move || {
                        view! {
                            <span class="feed-meta">
                                {move || {
                                    let target_name = members
                                        .get()
                                        .into_iter()
                                        .find(|member| {
                                            member.user_id == transfer_target.get()
                                        })
                                        .map(|member| member.display_name)
                                        .unwrap_or_default();
                                    tr_params(
                                        "libraries.transfer_confirm",
                                        &[("name", target_name.as_str())],
                                    )
                                }}
                            </span>
                            <button
                                type="button"
                                class="btn btn-primary"
                                data-testid="library-transfer-confirm"
                                disabled=move || pending.get().is_some()
                                on:click=transfer
                            >
                                {move || tr("libraries.transfer_ownership")}
                            </button>
                            <button
                                type="button"
                                class="btn"
                                disabled=move || pending.get().is_some()
                                on:click=move |_| confirming_transfer.set(false)
                            >
                                {move || tr("common.cancel")}
                            </button>
                        }
                    }
                >
                    <button
                        type="button"
                        class="btn"
                        data-testid="library-transfer"
                        disabled=move || {
                            pending.get().is_some() || transfer_target.get().is_empty()
                        }
                        on:click=move |_| confirming_transfer.set(true)
                    >
                        {move || tr("libraries.transfer_ownership")}
                    </button>
                </Show>
            </div>
            <div class="library-create library-danger-zone">
                <Show
                    when=move || !confirming_delete.get()
                    fallback=move || {
                        view! {
                            <span class="feed-meta">
                                {move || tr("libraries.delete_confirm")}
                            </span>
                            <button
                                type="button"
                                class="btn"
                                data-testid="library-delete-confirm"
                                disabled=move || pending.get().is_some()
                                on:click=move |_| delete.run(())
                            >
                                {move || tr("libraries.delete_library")}
                            </button>
                            <button
                                type="button"
                                class="btn"
                                disabled=move || pending.get().is_some()
                                on:click=move |_| confirming_delete.set(false)
                            >
                                {move || tr("common.cancel")}
                            </button>
                        }
                    }
                >
                    <button
                        type="button"
                        class="btn"
                        data-testid="library-delete"
                        disabled=move || pending.get().is_some()
                        on:click=move |_| confirming_delete.set(true)
                    >
                        {move || tr("libraries.delete_library")}
                    </button>
                </Show>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(owner: bool, whole: bool, sections: &[&str]) -> LibraryItem {
        LibraryItem {
            is_owner: owner,
            is_responsible_whole: whole,
            responsible_section_ids: sections.iter().map(|id| id.to_string()).collect(),
            ..LibraryItem::default()
        }
    }

    #[test]
    fn management_scope_mirrors_backend_rules() {
        let owner = library(true, false, &[]);
        assert!(manages_whole(&owner, false));
        assert!(manages_scope(&owner, false, None));
        assert!(has_management_scope(&owner, false));

        let whole = library(false, true, &[]);
        assert!(manages_whole(&whole, false));
        assert!(manages_scope(&whole, false, Some("s1")));

        // A section responsible manages only their section, never
        // the unsectioned area or the whole library.
        let section = library(false, false, &["s1"]);
        assert!(!manages_whole(&section, false));
        assert!(manages_scope(&section, false, Some("s1")));
        assert!(!manages_scope(&section, false, Some("s2")));
        assert!(!manages_scope(&section, false, None));
        assert!(has_management_scope(&section, false));

        let plain = library(false, false, &[]);
        assert!(!has_management_scope(&plain, false));
        // Admins manage everything (backend rule).
        assert!(manages_whole(&plain, true));
        assert!(manages_scope(&plain, true, None));
    }
}
