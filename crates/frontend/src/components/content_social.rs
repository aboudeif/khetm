//! Content-page social sections (Phase UI-4): related posts with
//! the composer entry point, contributions, live sessions and
//! debates associated with one node.
//!
//! Every list is the backend's node-filtered endpoint
//! (`node_kind` + `node_id`); visibility is re-evaluated
//! server-side on each read, so a section only ever renders what
//! the caller may see. Phase UI-5 completed the destinations:
//! rows link to the live/debate/contribution detail pages, and
//! contributions gain the shared create form with this node as
//! the preset association (live/debate keep their minimal
//! create entry points; full forms live on their listing
//! pages).
//! Components stay small and split (UI-2 view-type-depth lesson).

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, ContributionItem, DebateItem, LiveSessionItem, PostDetailItem, ReactionCountItem,
    create_debate, create_live_session, list_contributions_page, list_node_debates_page,
    list_node_live_sessions_page, list_posts_page, use_session, use_session_resolved,
};
use crate::components::contributions::{ContributionForm, ContributionFormMode};
use crate::components::icons::Icon;
use crate::components::social::{
    AttachmentPreview, PersonIdentity, ReactionControl, ReportButton, comment_count_label,
};
use crate::components::states::{EmptyState, ErrorState, LoadMore, LoadingState, SignInPrompt};
use crate::format::{format_datetime_ms, format_relative_now_ms};
use crate::i18n::{tr, tr_params};
use crate::pages::feed::PostComposer;

/// Localized live-status key; unknown values never render raw.
pub fn live_status_key(status: &str) -> &'static str {
    match status {
        "scheduled" => "live.status.scheduled",
        "live" => "live.status.live",
        "ended" => "live.status.ended",
        "cancelled" => "live.status.cancelled",
        _ => "content.status_unknown",
    }
}

/// Localized debate-status key; unknown values never render raw.
pub fn debate_status_key(status: &str) -> &'static str {
    match status {
        "open" => "debates.status.open",
        "closed" => "debates.status.closed",
        _ => "content.status_unknown",
    }
}

/// Localized contribution-kind key; unknown values never render raw.
pub fn contribution_kind_key(kind: &str) -> &'static str {
    match kind {
        "source" => "contributions.kind.source",
        "correction" => "contributions.kind.correction",
        "translation" => "contributions.kind.translation",
        "supporting_document" => "contributions.kind.supporting_document",
        "updated_version" => "contributions.kind.updated_version",
        "research_note" => "contributions.kind.research_note",
        _ => "contributions.kind.other",
    }
}

/// Loading / error-with-retry / empty states shared by the
/// content sections (plan §7: every list has all three).
#[component]
fn SectionStates(
    loading: RwSignal<bool>,
    error: RwSignal<Option<ApiError>>,
    is_empty: Signal<bool>,
    empty_key: &'static str,
    #[prop(into)] on_retry: Callback<()>,
) -> impl IntoView {
    view! {
        <Show when=move || loading.get() && is_empty.get() fallback=|| view! { <></> }>
            <LoadingState />
        </Show>
        {move || {
            error.get().map(|err| {
                view! { <ErrorState error=err on_retry=on_retry /> }
            })
        }}
        <Show
            when=move || !loading.get() && error.get().is_none() && is_empty.get()
            fallback=|| view! { <></> }
        >
            <EmptyState message_key=empty_key />
        </Show>
    }
}

/// Section heading row: title plus an optional "see all" link to
/// the existing listing page.
#[component]
fn SectionHeader(
    title_key: &'static str,
    #[prop(optional)] see_all_href: Option<&'static str>,
) -> impl IntoView {
    view! {
        <div class="content-section-header">
            <h2>{move || tr(title_key)}</h2>
            {see_all_href.map(|href| view! {
                <a class="btn btn-small" href=href>{move || tr("content.see_all")}</a>
            })}
        </div>
    }
}

/// One related post: author, relative time, body, attachments,
/// reactions, comment count and the canonical post link. Post
/// comments live on the post page (and inline in the feed); file
/// comments are a separate resource and never mixed in here.
#[component]
fn RelatedPostCard(post: PostDetailItem) -> impl IntoView {
    let attachments = post.attachments.clone();
    let reaction_count = ReactionCountItem::total(&post.reactions);
    let comment_count = post.comment_count;
    let post_href = format!("/posts/{}", crate::api::url_encode(&post.id));
    view! {
        <article class="feed-card" data-testid="related-post">
            <header class="feed-card-header">
                {match post.author_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=post.author_id.clone()
                            name=post.author_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=post.author_id.clone()
                            name=post.author_name.clone()
                        />
                    }
                    .into_any(),
                }}
                <p class="feed-meta">
                    <time title=format_datetime_ms(post.created_at)>
                        {format_relative_now_ms(post.created_at)}
                    </time>
                </p>
            </header>
            <p class="feed-post-body" dir="auto">{post.body.clone()}</p>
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
                    initial_count=reaction_count
                    initial_my_reaction=post.my_reaction.clone()
                />
                <a class="btn btn-small" data-testid="related-post-open" href=post_href>
                    {move || comment_count_label(comment_count)}
                    {" · "}
                    {move || tr("post.open")}
                </a>
                <ReportButton target_kind="post".to_string() target_id=post.id.clone() />
            </div>
        </article>
    }
}

/// Related posts + composer entry point. The composer creates a
/// post associated with this node; publishing reloads the list
/// from the server (never an optimistic local insert).
#[component]
pub fn RelatedPostsSection(node_kind: String, node_id: String) -> impl IntoView {
    let items: RwSignal<Vec<PostDetailItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let session = use_session();
    let resolved = use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let load_kind = node_kind.clone();
    let load_id = node_id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        let kind = load_kind.clone();
        let id = load_id.clone();
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_posts_page(Some(&kind), Some(&id), token.as_deref()).await {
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
    let reload: Callback<()> = Callback::new(move |()| load.run(false));
    view! {
        <section class="content-section" data-testid="content-posts">
            <SectionHeader title_key="content.related_posts" />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <SignInPrompt message_key="auth.sign_in_to_post" />
            </Show>
            <Show when=move || !anonymous.get() fallback=|| view! { <></> }>
                <PostComposer
                    node_kind=node_kind.clone()
                    node_id=node_id.clone()
                    on_published=Callback::new(move |()| load.run(false))
                />
            </Show>
            <SectionStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="content.posts_empty"
                on_retry=reload
            />
            <div class="feed-list">
                <For each=move || items.get() key=|post| post.id.clone() let:post>
                    <RelatedPostCard post=post />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="content-posts-load-more"
            />
        </section>
    }
}

/// One contribution with attribution and provenance. The
/// contributor is never presented as the original owner; the
/// declared original author and source note render exactly as
/// returned.
#[component]
fn ContributionRow(item: ContributionItem) -> impl IntoView {
    let kind_key = contribution_kind_key(&item.kind);
    let attachment = item.attachment.clone();
    view! {
        <article class="feed-card" data-testid="content-contribution">
            <p class="feed-card-line">
                <span class="contribution-chip">{move || tr(kind_key)}</span>
                <a
                    href=format!(
                        "/contributions/{}",
                        crate::api::url_encode(&item.id)
                    )
                    dir="auto"
                    data-testid="content-contribution-open"
                >
                    {item.title.clone()}
                </a>
            </p>
            {(!item.body.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.body.clone()}</p>
            })}
            <p class="feed-meta">
                {match item.author_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=item.author_id.clone()
                            name=item.author_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=item.author_id.clone()
                            name=item.author_name.clone()
                        />
                    }
                    .into_any(),
                }}
                {" · "}
                <time title=format_datetime_ms(item.created_at)>
                    {format_relative_now_ms(item.created_at)}
                </time>
            </p>
            {(!item.original_author.is_empty()).then(|| {
                let original = item.original_author.clone();
                view! {
                    <p class="feed-meta" dir="auto">
                        {move || tr_params(
                            "contributions.original_author",
                            &[("name", original.as_str())],
                        )}
                    </p>
                }
            })}
            {(!item.source_note.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.source_note.clone()}</p>
            })}
            {attachment.map(|attachment| view! {
                <AttachmentPreview attachment=attachment />
            })}
        </article>
    }
}

/// Contributions associated with the node: list linking to
/// detail pages, plus the shared create form with this node
/// preset as the association.
#[component]
pub fn ContributionsSection(node_kind: String, node_id: String) -> impl IntoView {
    let items: RwSignal<Vec<ContributionItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let session = use_session();
    let resolved = use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let load_kind = node_kind.clone();
    let load_id = node_id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        let kind = load_kind.clone();
        let id = load_id.clone();
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_contributions_page(None, Some(&kind), Some(&id), token.as_deref()).await {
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
    let reload: Callback<()> = Callback::new(move |()| load.run(false));
    let creating: RwSignal<bool> = RwSignal::new(false);
    let preset_kind = StoredValue::new(node_kind.clone());
    let preset_id = StoredValue::new(node_id.clone());
    view! {
        <section class="content-section" data-testid="content-contributions">
            <SectionHeader
                title_key="contributions.title"
                see_all_href="/contributions"
            />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <SignInPrompt message_key="auth.sign_in_to_contribute" />
            </Show>
            <Show when=move || !anonymous.get() fallback=|| view! { <></> }>
            <button
                type="button"
                class="btn btn-small"
                data-testid="content-contribution-create-open"
                aria-expanded=move || creating.get().to_string()
                on:click=move |_| creating.update(|open| *open = !*open)
            >
                {move || tr("contributions.create")}
            </button>
            <Show when=move || creating.get() fallback=|| view! { <></> }>
                <ContributionForm
                    mode=ContributionFormMode::Create {
                        preset: Some((
                            preset_kind.get_value(),
                            preset_id.get_value(),
                            String::new(),
                        )),
                    }
                    test_prefix="content-contribution-create"
                    on_saved=Callback::new(move |_: ContributionItem| {
                        creating.set(false);
                        load.run(false);
                    })
                    on_cancel=Callback::new(move |()| creating.set(false))
                />
            </Show>
            </Show>
            <SectionStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="content.contributions_empty"
                on_retry=reload
            />
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <ContributionRow item=item />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="content-contributions-load-more"
            />
        </section>
    }
}

/// Create-entry submit: (title, description, completion callback).
type CreateEntrySubmit = Callback<(String, String, Callback<Result<(), ApiError>>)>;

/// Minimal create entry point shared by live sessions and
/// debates: title (required) + description, single-flight with
/// pending/error/success states. `on_submit` performs the real
/// API call; success reloads the owning list from the server.
#[component]
fn CreateEntryForm(
    test_prefix: &'static str,
    title_key: &'static str,
    submit_key: &'static str,
    #[prop(into)] on_submit: CreateEntrySubmit,
) -> impl IntoView {
    let open: RwSignal<bool> = RwSignal::new(false);
    let title: RwSignal<String> = RwSignal::new(String::new());
    let description: RwSignal<String> = RwSignal::new(String::new());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let created: RwSignal<bool> = RwSignal::new(false);
    let submit = Callback::new(move |()| {
        let title_value = title.get().trim().to_string();
        if pending.get() || title_value.is_empty() {
            return;
        }
        pending.set(true);
        error.set(None);
        created.set(false);
        let done = Callback::new(move |result: Result<(), ApiError>| {
            match result {
                Ok(()) => {
                    title.set(String::new());
                    description.set(String::new());
                    open.set(false);
                    created.set(true);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
        on_submit.run((title_value, description.get().trim().to_string(), done));
    });
    view! {
        <div class="content-create-entry">
            <button
                type="button"
                class="btn btn-small"
                data-testid=format!("{test_prefix}-open")
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|value| *value = !*value)
            >
                {move || tr(title_key)}
            </button>
            <Show when=move || created.get() fallback=|| view! { <></> }>
                <p class="success" role="status" data-testid=format!("{test_prefix}-created")>
                    {move || tr("content.created")}
                </p>
            </Show>
            <Show when=move || open.get() fallback=|| view! { <></> }>
                <div class="content-create-form">
                    <label class="form-field">
                        <span>{move || tr("content.entry_title")}</span>
                        <input
                            type="text"
                            dir="auto"
                            data-testid=format!("{test_prefix}-title")
                            prop:value=move || title.get()
                            on:input=move |ev| title.set(event_target_value(&ev))
                        />
                    </label>
                    <label class="form-field">
                        <span>{move || tr("content.entry_description")}</span>
                        <textarea
                            rows="2"
                            dir="auto"
                            data-testid=format!("{test_prefix}-description")
                            prop:value=move || description.get()
                            on:input=move |ev| description.set(event_target_value(&ev))
                        ></textarea>
                    </label>
                    <div class="row-actions">
                        <button
                            type="button"
                            class="btn btn-primary btn-small"
                            data-testid=format!("{test_prefix}-submit")
                            disabled=move || pending.get() || title.get().trim().is_empty()
                            on:click=move |_| submit.run(())
                        >
                            {move || tr(submit_key)}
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
                    <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                        <p class="error" role="alert">
                            {move || error.get().map(|err| err.message()).unwrap_or_default()}
                        </p>
                    </Show>
                </div>
            </Show>
        </div>
    }
}

/// One live session summary. Transport is the external join URL
/// seam only, labelled external; nothing implies streaming.
#[component]
fn LiveRow(item: LiveSessionItem) -> impl IntoView {
    let status_key = live_status_key(&item.status);
    let is_live = item.status == "live";
    let viewers = item.viewer_count.to_string();
    let scheduled = item
        .scheduled_at
        .filter(|_| item.status == "scheduled")
        .map(format_datetime_ms);
    let join_url = item.join_url.clone();
    view! {
        <article class="feed-card" data-testid="content-live-session">
            <p class="feed-card-line">
                {if is_live {
                    view! { <span class="live-badge">{move || tr("feed.live_badge")}</span> }
                        .into_any()
                } else {
                    view! {
                        <span class="feed-kind-chip">{move || tr(status_key)}</span>
                    }
                        .into_any()
                }}
                <strong dir="auto">{item.title.clone()}</strong>
            </p>
            {(!item.description.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.description.clone()}</p>
            })}
            <p class="feed-meta">
                {match item.host_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=item.host_id.clone()
                            name=item.host_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=item.host_id.clone()
                            name=item.host_name.clone()
                        />
                    }
                    .into_any(),
                }}
                {" · "}
                {move || tr_params("live.viewers_count", &[("count", viewers.as_str())])}
                {scheduled.map(|when| view! {
                    {" · "}
                    {move || tr_params("live.scheduled_for", &[("date", when.as_str())])}
                })}
            </p>
            <div class="feed-card-actions">
                <a
                    class="btn btn-small"
                    data-testid="content-live-open"
                    href=format!("/live/{}", crate::api::url_encode(&item.id))
                >
                    {move || tr("feed.open_live")}
                </a>
                {join_url.map(|url| view! {
                    <a
                        class="btn btn-small"
                        href=url
                        target="_blank"
                        rel="noopener noreferrer"
                    >
                        {move || tr("live.external_join")}
                        {" "}
                        <Icon kind="external-link" />
                    </a>
                })}
            </div>
        </article>
    }
}

/// Live sessions associated with the node + create entry point.
#[component]
pub fn LiveSection(
    node_kind: String,
    node_id: String,
    #[prop(optional)] can_create: bool,
) -> impl IntoView {
    let items: RwSignal<Vec<LiveSessionItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let session = use_session();
    let resolved = use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let load_kind = node_kind.clone();
    let load_id = node_id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        let kind = load_kind.clone();
        let id = load_id.clone();
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_node_live_sessions_page(&kind, &id, token.as_deref()).await {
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
    let reload: Callback<()> = Callback::new(move |()| load.run(false));
    let create_kind = node_kind.clone();
    let create_id = node_id.clone();
    let on_submit = Callback::new(
        move |(title, description, done): (String, String, Callback<Result<(), ApiError>>)| {
            let kind = create_kind.clone();
            let id = create_id.clone();
            spawn_local(async move {
                let result = create_live_session(&kind, &id, &title, &description)
                    .await
                    .map(|_| ());
                if result.is_ok() {
                    load.run(false);
                }
                done.run(result);
            });
        },
    );
    view! {
        <section class="content-section" data-testid="content-live">
            <SectionHeader title_key="live.title" see_all_href="/live" />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <SignInPrompt message_key="auth.sign_in_to_broadcast" />
            </Show>
            <Show when=move || !anonymous.get() && !can_create fallback=|| view! { <></> }>
                <p class="hint" data-testid="content-live-unavailable">
                    {move || tr("content.broadcast_unavailable")}
                </p>
            </Show>
            <Show when=move || !anonymous.get() && can_create fallback=|| view! { <></> }>
                <CreateEntryForm
                    test_prefix="content-live-create"
                    title_key="content.live_create"
                    submit_key="content.live_create_submit"
                    on_submit=on_submit
                />
            </Show>
            <SectionStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="content.live_empty"
                on_retry=reload
            />
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <LiveRow item=item />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="content-live-load-more"
            />
        </section>
    }
}

/// One debate summary.
#[component]
fn DebateRow(item: DebateItem) -> impl IntoView {
    let status_key = debate_status_key(&item.status);
    let participants = item.participant_count.to_string();
    let arguments = item.argument_count.to_string();
    view! {
        <article class="feed-card" data-testid="content-debate">
            <p class="feed-card-line">
                <span class="debate-chip">{move || tr(status_key)}</span>
                <strong dir="auto">{item.title.clone()}</strong>
            </p>
            {(!item.description.is_empty()).then(|| view! {
                <p class="feed-meta" dir="auto">{item.description.clone()}</p>
            })}
            <p class="feed-meta">
                {match item.creator_avatar_url.clone() {
                    Some(url) => view! {
                        <PersonIdentity
                            user_id=item.creator_id.clone()
                            name=item.creator_name.clone()
                            avatar_url=url
                        />
                    }
                    .into_any(),
                    None => view! {
                        <PersonIdentity
                            user_id=item.creator_id.clone()
                            name=item.creator_name.clone()
                        />
                    }
                    .into_any(),
                }}
                {" · "}
                {move || tr_params(
                    "debates.meta",
                    &[
                        ("participants", participants.as_str()),
                        ("arguments", arguments.as_str()),
                    ],
                )}
            </p>
            <div class="feed-card-actions">
                <a
                    class="btn btn-small"
                    data-testid="content-debate-open"
                    href=format!("/debates/{}", crate::api::url_encode(&item.id))
                >
                    {move || tr("feed.open_debates")}
                </a>
            </div>
        </article>
    }
}

/// Debates associated with the node + create entry point.
#[component]
pub fn DebatesSection(
    node_kind: String,
    node_id: String,
    #[prop(optional)] can_create: bool,
) -> impl IntoView {
    let items: RwSignal<Vec<DebateItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let session = use_session();
    let resolved = use_session_resolved();
    let anonymous = Signal::derive(move || resolved.get() && session.get().is_none());
    let load_kind = node_kind.clone();
    let load_id = node_id.clone();
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        let kind = load_kind.clone();
        let id = load_id.clone();
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_node_debates_page(&kind, &id, token.as_deref()).await {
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
    let reload: Callback<()> = Callback::new(move |()| load.run(false));
    let create_kind = node_kind.clone();
    let create_id = node_id.clone();
    let on_submit = Callback::new(
        move |(title, description, done): (String, String, Callback<Result<(), ApiError>>)| {
            let kind = create_kind.clone();
            let id = create_id.clone();
            spawn_local(async move {
                let result = create_debate(&kind, &id, &title, &description)
                    .await
                    .map(|_| ());
                if result.is_ok() {
                    load.run(false);
                }
                done.run(result);
            });
        },
    );
    view! {
        <section class="content-section" data-testid="content-debates">
            <SectionHeader title_key="debates.title" see_all_href="/debates" />
            <Show when=move || anonymous.get() fallback=|| view! { <></> }>
                <SignInPrompt message_key="auth.sign_in_to_debate" />
            </Show>
            <Show when=move || !anonymous.get() && !can_create fallback=|| view! { <></> }>
                <p class="hint" data-testid="content-debate-unavailable">
                    {move || tr("content.debate_unavailable")}
                </p>
            </Show>
            <Show when=move || !anonymous.get() && can_create fallback=|| view! { <></> }>
                <CreateEntryForm
                    test_prefix="content-debate-create"
                    title_key="content.debate_create"
                    submit_key="content.debate_create_submit"
                    on_submit=on_submit
                />
            </Show>
            <SectionStates
                loading=loading
                error=error
                is_empty=Signal::derive(move || items.get().is_empty())
                empty_key="content.debates_empty"
                on_retry=reload
            />
            <div class="feed-list">
                <For each=move || items.get() key=|item| item.id.clone() let:item>
                    <DebateRow item=item />
                </For>
            </div>
            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="content-debates-load-more"
            />
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_kind_keys_never_render_raw_values() {
        assert_eq!(live_status_key("live"), "live.status.live");
        assert_eq!(live_status_key("bogus"), "content.status_unknown");
        assert_eq!(debate_status_key("open"), "debates.status.open");
        assert_eq!(debate_status_key("bogus"), "content.status_unknown");
        assert_eq!(
            contribution_kind_key("correction"),
            "contributions.kind.correction"
        );
        assert_eq!(contribution_kind_key("bogus"), "contributions.kind.other");
    }
}
