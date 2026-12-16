//! Shared social components (Phases UI-2/UI-3): actor identity,
//! attachment/node previews, reaction controls, the report form,
//! the follow toggle, and the dedicated post-comments component.
//!
//! Wave 1 DTOs carry `avatar_url` on social summaries and full
//! attachment metadata (owner, MIME/category, size, thumbnail,
//! page count); previews render exactly those fields, with an
//! initials/type fallback when a field is absent — never a
//! guessed URL or invented metadata. Anonymous visitors see
//! counts and content, with sign-in prompts instead of mutation
//! controls.
//!
//! Authorization is the server's: controls render from returned
//! state (own comment, my reaction), every mutation surfaces a
//! localized error, and the visible state is refreshed from the
//! server response after success.

use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

use crate::api::{
    ApiError, AttachmentItem, CopyrightClaim, NodeSummaryItem, PostCommentItem,
    create_post_comment, delete_post, delete_post_comment, follow_target, list_post_comments_page,
    remove_reaction, report_target_full, set_reaction, unfollow_target, update_post,
    update_post_comment, use_session, use_session_resolved,
};
use crate::components::icons::Icon;
use crate::components::states::{LoadMore, SignInPrompt};
use crate::constants::{COPYRIGHT_FIELD_MAX_CHARS, POST_BODY_MAX_CHARS, REPORT_DETAILS_MAX_CHARS};
use crate::format::{format_datetime_ms, format_relative_now_ms, format_size, split_file_name};
use crate::i18n::{tr, tr_params};

/// Initials for the actor avatar fallback: first alphanumeric
/// character of the first two words, uppercased. `?` when the
/// name carries none (never an empty avatar).
pub fn initials_for_name(name: &str) -> String {
    let mut initials = String::new();
    for word in name.split_whitespace() {
        if let Some(ch) = word.chars().find(|ch| ch.is_alphanumeric()) {
            initials.extend(ch.to_uppercase());
            if initials.chars().count() >= 2 {
                break;
            }
        }
    }
    if initials.is_empty() {
        "?".to_string()
    } else {
        initials
    }
}

/// Actor avatar. Social summary DTOs carry no `avatar_url`
/// (documented contract gap), so summaries render initials; the
/// full profile DTO does carry one, and callers that have it pass
/// it here. A failed image load falls back to initials — never a
/// broken-image glyph, and never a guessed avatar URL.
/// Decorative: the adjacent name link carries the identity.
#[component]
pub fn ActorAvatar(
    name: String,
    avatar_url: Option<String>,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    let failed: RwSignal<bool> = RwSignal::new(false);
    let initials = initials_for_name(&name);
    view! {
        <span
            class="actor-avatar"
            class:actor-avatar-large=large
            aria-hidden="true"
            data-testid="actor-avatar"
        >
            {move || match avatar_url.clone() {
                Some(url) if !failed.get() => view! {
                    <img
                        class="actor-avatar-img"
                        src=url
                        alt=""
                        on:error=move |_| failed.set(true)
                    />
                }
                    .into_any(),
                _ => view! { <span>{initials.clone()}</span> }.into_any(),
            }}
        </span>
    }
}

/// Reusable person identity: avatar + display name linking to the
/// profile. Used in feed cards, comments, members, followers,
/// recommendations and management lists so identity rendering
/// (initials fallback, `dir="auto"`, profile route) is identical
/// everywhere. `avatar_url` is only passed where the DTO actually
/// returns one (the full profile); summaries pass `None`.
#[component]
pub fn PersonIdentity(
    user_id: String,
    name: String,
    #[prop(optional)] avatar_url: Option<String>,
) -> impl IntoView {
    let href = format!("/users/{user_id}");
    view! {
        <span class="person-identity">
            <ActorAvatar name=name.clone() avatar_url=avatar_url />
            <a href=href dir="auto" data-testid="person-identity-link">
                {name}
            </a>
        </span>
    }
}

/// Follow/unfollow toggle with pending and localized error state
/// (plan §7). The label reflects the server-confirmed state
/// only; a failed request leaves the previous state and shows
/// why. `on_changed` reports the confirmed state so owners can
/// refresh counts. Moved here in UI-3 from the feed page so
/// libraries and profiles share the exact same control.
#[component]
pub fn FollowButton(
    target_kind: &'static str,
    target_id: String,
    initial_following: bool,
    #[prop(optional)] test_id: Option<&'static str>,
    #[prop(optional)] primary: bool,
    #[prop(optional)] on_changed: Option<Callback<bool>>,
) -> impl IntoView {
    let following: RwSignal<bool> = RwSignal::new(initial_following);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let session = use_session();
    let resolved = use_session_resolved();
    let target_id = StoredValue::new(target_id);
    view! {
        <Show
            when=move || !resolved.get() || session.get().is_some()
            fallback=|| view! {
                <a class="btn btn-small" href="/login" data-testid="follow-sign-in">
                    {move || tr("social.follow")}
                </a>
            }
        >
        <span class="follow-button-wrap">
            <button
                type="button"
                class="btn btn-small"
                class:btn-primary=move || primary && !following.get()
                data-testid=test_id.unwrap_or("follow-toggle")
                aria-pressed=move || following.get().to_string()
                disabled=move || pending.get()
                on:click=move |_| {
                    if pending.get() {
                        return;
                    }
                    pending.set(true);
                    error.set(None);
                    let was_following = following.get();
                    // Plain clone: a StoredValue read inside the
                    // async task panics if the parent recreated
                    // this button while the request was in flight.
                    let target_id = target_id.get_value();
                    spawn_local(async move {
                        let result = if was_following {
                            unfollow_target(target_kind, &target_id).await
                        } else {
                            follow_target(target_kind, &target_id).await
                        };
                        match result {
                            Ok(()) => {
                                following.set(!was_following);
                                if let Some(callback) = on_changed {
                                    callback.run(!was_following);
                                }
                            }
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
        </Show>
    }
}

/// Localized library visibility label (`public` | `members`);
/// unknown values get a localized unknown label, never raw enum
/// text.
pub fn library_visibility_label(visibility: &str) -> String {
    match visibility {
        "public" => tr("libraries.visibility_public"),
        "members" => tr("libraries.visibility_members"),
        _ => tr("libraries.visibility_unknown"),
    }
}

/// Localized membership-policy label (`open` | `approval` |
/// `invitation`); unknown values get a localized unknown label.
pub fn membership_policy_label(policy: &str) -> String {
    match policy {
        "open" => tr("libraries.policy_open"),
        "approval" => tr("libraries.policy_approval"),
        "invitation" => tr("libraries.policy_invitation"),
        _ => tr("libraries.policy_unknown"),
    }
}

/// Localized sharing-mode label (`private` | `selected` |
/// `public`); unknown values get a localized unknown label, never
/// the raw enum text.
pub fn sharing_mode_label(mode: &str) -> String {
    match mode {
        "private" => tr("sharing.private"),
        "selected" => tr("sharing.selected"),
        "public" => tr("sharing.public"),
        _ => tr("sharing.unknown"),
    }
}

/// Icon kind for a file name, from its extension. The attachment
/// DTO has no category/mime, so the extension is all the preview
/// may honestly use.
pub fn file_icon_kind(name: &str) -> &'static str {
    let (_, ext) = split_file_name(name);
    match ext.map(|ext| ext.to_ascii_lowercase()).as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif") => "image",
        Some("mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac") => "audio",
        Some("mp4" | "webm" | "mov" | "mkv" | "avi") => "video",
        _ => "file",
    }
}

/// Uppercase extension badge (`PDF`, `MP3`, …), or the localized
/// generic file label when the name has no extension.
pub fn file_type_badge(name: &str) -> String {
    match split_file_name(name).1 {
        Some(ext) => ext.to_uppercase(),
        None => tr("feed.file_type_generic"),
    }
}

/// One post attachment as a content preview card: type badge,
/// name, localized sharing mode, safe navigation to the file's
/// content page (Phase UI-4; the page itself answers not-found
/// for content the caller may not read, so no metadata leaks
/// through the link). Only DTO fields are shown.
#[component]
pub fn AttachmentPreview(attachment: AttachmentItem) -> impl IntoView {
    let href = format!("/content/{}", crate::api::url_encode(&attachment.file_id));
    let badge = file_type_badge(&attachment.name);
    let icon = match attachment.category.as_str() {
        "image" => "image",
        "audio" => "audio",
        "video" => "video",
        _ => file_icon_kind(&attachment.name),
    };
    let sharing = sharing_mode_label(&attachment.sharing_mode);
    let size = attachment
        .size_bytes
        .filter(|size| *size >= 0)
        .map(|size| format_size(size as u64));
    let pages = attachment.page_count.filter(|count| *count > 0);
    let thumbnail = attachment
        .thumbnail_url
        .clone()
        .filter(|_| attachment.thumbnail_status == "ready");
    let thumb_failed: RwSignal<bool> = RwSignal::new(false);
    view! {
        <a class="feed-attachment" data-testid="post-attachment" href=href>
            {match thumbnail {
                Some(url) => view! {
                    <span class="attachment-thumb" aria-hidden="true">
                        <Show
                            when=move || !thumb_failed.get()
                            fallback=move || view! {
                                <span class="attachment-badge">
                                    <Icon kind=icon />
                                    <span>{badge.clone()}</span>
                                </span>
                            }
                        >
                            <img
                                src=url.clone()
                                alt=""
                                loading="lazy"
                                on:error=move |_| thumb_failed.set(true)
                            />
                        </Show>
                    </span>
                }
                .into_any(),
                None => view! {
                    <span class="attachment-badge" aria-hidden="true">
                        <Icon kind=icon />
                        <span>{badge}</span>
                    </span>
                }
                .into_any(),
            }}
            <span class="attachment-main">
                <span class="attachment-name" dir="auto">
                    {attachment.name.clone()}
                </span>
                <span class="feed-meta">
                    {sharing}
                    {size.map(|size| view! { {" · "} {size} })}
                    {pages.map(|count| {
                        let count = count.to_string();
                        view! {
                            {" · "}
                            {move || {
                                tr_params(
                                    "content.page_count",
                                    &[("count", count.as_str())],
                                )
                            }}
                        }
                    })}
                </span>
            </span>
        </a>
    }
}

/// One file/folder activity target as a preview card: icon, name,
/// localized sharing mode and (for files, when returned) the
/// formatted size. Navigation goes to the node's content page
/// (Phase UI-4), which re-checks read access server-side.
#[component]
pub fn NodePreview(node: NodeSummaryItem) -> impl IntoView {
    let href = format!("/content/{}", crate::api::url_encode(&node.id));
    let icon = if node.kind == "folder" {
        "folder"
    } else {
        match node.category.as_deref() {
            Some("image") => "image",
            Some("audio") => "audio",
            Some("video") => "video",
            _ => file_icon_kind(&node.name),
        }
    };
    let badge = if node.kind == "folder" {
        None
    } else {
        Some(file_type_badge(&node.name))
    };
    let sharing = sharing_mode_label(&node.sharing_mode);
    let size = node
        .size_bytes
        .filter(|size| *size >= 0)
        .map(|size| format_size(size as u64));
    view! {
        <a class="feed-attachment" data-testid="node-preview" href=href>
            <span class="attachment-badge" aria-hidden="true">
                <Icon kind=icon />
                {badge.map(|badge| view! { <span>{badge}</span> })}
            </span>
            <span class="attachment-main">
                <span class="attachment-name" dir="auto">
                    {node.name.clone()}
                </span>
                <span class="feed-meta">
                    {sharing}
                    {size.map(|size| view! { {" · "} {size} })}
                </span>
            </span>
        </a>
    }
}

/// The reaction catalog, mirroring the backend `REACTION_KINDS`.
pub const REACTION_KINDS: [&str; 3] = ["like", "love", "insightful"];

/// Reaction control for one target (`post`, `post_comment`, …):
/// one toggle per kind plus the total count. Clicking the active
/// kind removes the reaction; clicking another replaces it.
/// Pending disables the control; failures show a localized error
/// and leave the previous state untouched; success adopts the
/// server's breakdown verbatim.
#[component]
pub fn ReactionControl(
    target_kind: &'static str,
    target_id: String,
    initial_count: i64,
    initial_my_reaction: Option<String>,
) -> impl IntoView {
    let count: RwSignal<i64> = RwSignal::new(initial_count);
    let my_reaction: RwSignal<Option<String>> = RwSignal::new(initial_my_reaction);
    let session = use_session();
    let resolved = use_session_resolved();
    let signed_in = Signal::derive(move || !resolved.get() || session.get().is_some());
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let target_id = StoredValue::new(target_id);

    let toggle = Callback::new(move |kind: &'static str| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        let removing = my_reaction.get().as_deref() == Some(kind);
        spawn_local(async move {
            let result = if removing {
                remove_reaction(target_kind, &target_id.get_value()).await
            } else {
                set_reaction(target_kind, &target_id.get_value(), kind).await
            };
            match result {
                Ok(state) => {
                    count.set(crate::api::ReactionCountItem::total(&state.reactions));
                    my_reaction.set(state.my_reaction);
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    });

    view! {
        <span class="reaction-control" data-testid="reaction-control">
            <span class="reaction-count" data-testid="reaction-count">
                {move || count.get().to_string()}
            </span>
            <For each=move || REACTION_KINDS.to_vec() key=|kind| *kind let:kind>
                <button
                    type="button"
                    class="btn btn-small reaction-btn"
                    class:active=move || my_reaction.get().as_deref() == Some(kind)
                    data-testid=format!("reaction-{kind}")
                    aria-pressed=move || {
                        (my_reaction.get().as_deref() == Some(kind)).to_string()
                    }
                    disabled=move || pending.get() || !signed_in.get()
                    title=move || {
                        if signed_in.get() {
                            String::new()
                        } else {
                            tr("auth.sign_in_to_react")
                        }
                    }
                    on:click=move |_| toggle.run(kind)
                >
                    {move || tr(&format!("reaction.{kind}"))}
                </button>
            </For>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <span class="error reaction-error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </span>
            </Show>
        </span>
    }
}

/// Report categories, mirroring the backend `REPORT_CATEGORIES`.
pub const REPORT_CATEGORIES: [&str; 5] = ["copyright", "abuse", "spam", "privacy", "other"];

/// Report form for one target: category select + optional
/// details, with pending/error/success states. Replaces the old
/// hardcoded-`other` one-click report everywhere it is used.
#[component]
pub fn ReportForm(
    target_kind: String,
    target_id: String,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let category: RwSignal<String> = RwSignal::new("other".to_string());
    let details: RwSignal<String> = RwSignal::new(String::new());
    let claimant_name: RwSignal<String> = RwSignal::new(String::new());
    let claimant_contact: RwSignal<String> = RwSignal::new(String::new());
    let original_work: RwSignal<String> = RwSignal::new(String::new());
    let evidence_url: RwSignal<String> = RwSignal::new(String::new());
    let validation_error: RwSignal<Option<&'static str>> = RwSignal::new(None);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let sent: RwSignal<bool> = RwSignal::new(false);
    let target_kind = StoredValue::new(target_kind);
    let target_id = StoredValue::new(target_id);

    let submit = move |_| {
        if pending.get() || sent.get() {
            return;
        }
        let category_value = category.get();
        let claim = if category_value == "copyright" {
            let claim = CopyrightClaim {
                claimant_name: claimant_name.get(),
                claimant_contact: claimant_contact.get(),
                original_work: original_work.get(),
                evidence_url: evidence_url.get(),
            };
            if claim.claimant_name.trim().is_empty()
                || claim.claimant_contact.trim().is_empty()
                || claim.original_work.trim().is_empty()
            {
                validation_error.set(Some("trust.copyright_required"));
                return;
            }
            Some(claim)
        } else {
            None
        };
        validation_error.set(None);
        pending.set(true);
        error.set(None);
        let details_value = details.get();
        spawn_local(async move {
            match report_target_full(
                &target_kind.get_value(),
                &target_id.get_value(),
                &category_value,
                details_value.trim(),
                claim.as_ref(),
            )
            .await
            {
                Ok(()) => sent.set(true),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    };

    view! {
        <form
            class="report-form"
            data-testid="report-form"
            aria-label=move || tr("trust.report_title")
            on:submit=move |ev| ev.prevent_default()
        >
            <h3>{move || tr("trust.report_title")}</h3>
            <Show when=move || sent.get() fallback=|| view! { <></> }>
                <p class="success" role="status" data-testid="report-success">
                    {move || tr("trust.report_success")}
                </p>
            </Show>
            <Show when=move || !sent.get() fallback=|| view! { <></> }>
                <label>
                    {move || tr("trust.report_category")}
                    <select
                        data-testid="report-category"
                        prop:value=move || category.get()
                        on:change=move |ev| category.set(event_target_value(&ev))
                    >
                        <For
                            each=move || REPORT_CATEGORIES.to_vec()
                            key=|kind| *kind
                            let:kind
                        >
                            <option value=kind>
                                {move || tr(&format!("trust.category.{kind}"))}
                            </option>
                        </For>
                    </select>
                </label>
                <label>
                    {move || tr("trust.report_details")}
                    <textarea
                        rows="3"
                        dir="auto"
                        data-testid="report-details"
                        placeholder=move || tr("trust.report_details_placeholder")
                        prop:value=move || details.get()
                        maxlength=REPORT_DETAILS_MAX_CHARS.to_string()
                        on:input=move |ev| details.set(event_target_value(&ev))
                    ></textarea>
                </label>
                <Show
                    when=move || category.get() == "copyright"
                    fallback=|| view! { <></> }
                >
                    <fieldset class="copyright-intake" data-testid="copyright-intake">
                        <legend>{move || tr("trust.copyright_title")}</legend>
                        <p class="hint">{move || tr("trust.copyright_note")}</p>
                        <label>
                            {move || tr("trust.claimant_name")}
                            <input
                                type="text"
                                required
                                data-testid="copyright-claimant-name"
                                maxlength=COPYRIGHT_FIELD_MAX_CHARS.to_string()
                                prop:value=move || claimant_name.get()
                                on:input=move |ev| claimant_name.set(event_target_value(&ev))
                            />
                        </label>
                        <label>
                            {move || tr("trust.claimant_contact")}
                            <input
                                type="text"
                                required
                                data-testid="copyright-claimant-contact"
                                maxlength=COPYRIGHT_FIELD_MAX_CHARS.to_string()
                                prop:value=move || claimant_contact.get()
                                on:input=move |ev| claimant_contact.set(event_target_value(&ev))
                            />
                        </label>
                        <label>
                            {move || tr("trust.original_work")}
                            <input
                                type="text"
                                required
                                data-testid="copyright-original-work"
                                maxlength=COPYRIGHT_FIELD_MAX_CHARS.to_string()
                                prop:value=move || original_work.get()
                                on:input=move |ev| original_work.set(event_target_value(&ev))
                            />
                        </label>
                        <label>
                            {move || tr("trust.evidence_url")}
                            <input
                                type="url"
                                data-testid="copyright-evidence-url"
                                maxlength=COPYRIGHT_FIELD_MAX_CHARS.to_string()
                                prop:value=move || evidence_url.get()
                                on:input=move |ev| evidence_url.set(event_target_value(&ev))
                            />
                        </label>
                    </fieldset>
                </Show>
                <Show when=move || validation_error.get().is_some() fallback=|| view! { <></> }>
                    <p class="error" role="alert" data-testid="report-validation-error">
                        {move || validation_error.get().map(tr).unwrap_or_default()}
                    </p>
                </Show>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>
            <div class="row-actions">
                <Show when=move || !sent.get() fallback=|| view! { <></> }>
                    <button
                        type="submit"
                        class="btn btn-primary btn-small"
                        data-testid="report-submit"
                        disabled=move || pending.get()
                        on:click=submit
                    >
                        {move || tr("trust.report_submit")}
                    </button>
                </Show>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="report-close"
                    disabled=move || pending.get()
                    on:click=move |_| on_close.run(())
                >
                    {move || tr("common.close")}
                </button>
            </div>
        </form>
    }
}

/// A Report button that opens the [`ReportForm`] inline (and
/// closes it again). Used directly on non-post cards and inside
/// the post more-actions menu.
#[component]
pub fn ReportButton(target_kind: String, target_id: String) -> impl IntoView {
    let session = use_session();
    let resolved = use_session_resolved();
    let open: RwSignal<bool> = RwSignal::new(false);
    let target_kind = StoredValue::new(target_kind);
    let target_id = StoredValue::new(target_id);
    view! {
        <Show
            when=move || !resolved.get() || session.get().is_some()
            fallback=|| view! { <></> }
        >
        <span class="report-button-wrap">
            <button
                type="button"
                class="btn btn-small"
                data-testid="report-open"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|value| *value = !*value)
            >
                {move || tr("trust.report")}
            </button>
            <Show when=move || open.get() fallback=|| view! { <></> }>
                <ReportForm
                    target_kind=target_kind.get_value()
                    target_id=target_id.get_value()
                    on_close=Callback::new(move |()| open.set(false))
                />
            </Show>
        </span>
        </Show>
    }
}

/// Dedicated post-comments component (plan §5.3): list, create,
/// one-level replies, edit/delete for the author (or an admin,
/// matching the server rule), per-comment reactions, and
/// loading/error/empty states. The list is refetched after every
/// successful mutation; `on_count_changed` reports the new total
/// so the owning card's comment count stays honest. Post
/// comments are a separate resource from file comments — this
/// never touches the file `CommentsPanel`.
#[component]
pub fn PostComments(
    post_id: String,
    #[prop(optional)] on_count_changed: Option<Callback<i64>>,
) -> impl IntoView {
    let session = use_session();
    let comments: RwSignal<Vec<PostCommentItem>> = RwSignal::new(Vec::new());
    let loading: RwSignal<bool> = RwSignal::new(false);
    let load_error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let action_error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let draft: RwSignal<String> = RwSignal::new(String::new());
    let submitting: RwSignal<bool> = RwSignal::new(false);
    // Inline per-comment UI state, keyed by comment id.
    let reply_to: RwSignal<Option<String>> = RwSignal::new(None);
    let reply_draft: RwSignal<String> = RwSignal::new(String::new());
    let editing: RwSignal<Option<String>> = RwSignal::new(None);
    let edit_draft: RwSignal<String> = RwSignal::new(String::new());
    let confirming_delete: RwSignal<Option<String>> = RwSignal::new(None);
    let busy: RwSignal<Option<String>> = RwSignal::new(None);
    let post_id = StoredValue::new(post_id);
    let on_count_changed = StoredValue::new(on_count_changed);
    let next_token: RwSignal<Option<String>> = RwSignal::new(None);
    let has_more: RwSignal<bool> = RwSignal::new(false);
    let has_items: RwSignal<bool> = RwSignal::new(false);
    let resolved = use_session_resolved();

    // Cursor pages (§2.18): first page replaces, load-more
    // appends without duplicates (ids already shown are skipped
    // defensively; the cursor itself is stable server-side).
    let load: Callback<bool> = Callback::new(move |append: bool| {
        if loading.get() {
            return;
        }
        loading.set(true);
        let token = if append { next_token.get() } else { None };
        spawn_local(async move {
            match list_post_comments_page(&post_id.get_value(), token.as_deref()).await {
                Ok(page) => {
                    load_error.set(None);
                    has_more.set(page.next_page_token.is_some());
                    next_token.set(page.next_page_token);
                    if append {
                        comments.update(|current| {
                            for item in page.items {
                                if !current.iter().any(|seen| seen.id == item.id) {
                                    current.push(item);
                                }
                            }
                        });
                    } else {
                        comments.set(page.items);
                    }
                    has_items.set(!comments.get().is_empty());
                    if let Some(callback) = on_count_changed.get_value() {
                        callback.run(comments.get().len() as i64);
                    }
                }
                Err(err) => load_error.set(Some(err)),
            }
            loading.set(false);
        });
    });
    load.run(false);
    let reload: Callback<()> = Callback::new(move |()| load.run(false));

    let submit_new = move |_| {
        let body = draft.get();
        if body.trim().is_empty() || submitting.get() {
            return;
        }
        submitting.set(true);
        action_error.set(None);
        spawn_local(async move {
            match create_post_comment(&post_id.get_value(), body.trim(), None).await {
                Ok(_) => {
                    draft.set(String::new());
                    reload.run(());
                }
                Err(err) => action_error.set(Some(err)),
            }
            submitting.set(false);
        });
    };

    // Shared mutation runner for reply/edit/delete: marks the
    // comment busy, surfaces failures, refetches on success.
    let mutate: Callback<(String, Mutation)> =
        Callback::new(move |(comment_id, mutation): (String, Mutation)| {
            if busy.get().is_some() {
                return;
            }
            busy.set(Some(comment_id.clone()));
            action_error.set(None);
            spawn_local(async move {
                let result = match &mutation {
                    Mutation::Reply(body) => {
                        create_post_comment(&post_id.get_value(), body, Some(&comment_id))
                            .await
                            .map(|_| ())
                    }
                    Mutation::Edit(body) => {
                        update_post_comment(&comment_id, body).await.map(|_| ())
                    }
                    Mutation::Delete => delete_post_comment(&comment_id).await,
                };
                match result {
                    Ok(()) => {
                        reply_to.set(None);
                        reply_draft.set(String::new());
                        editing.set(None);
                        confirming_delete.set(None);
                        reload.run(());
                    }
                    Err(err) => action_error.set(Some(err)),
                }
                busy.set(None);
            });
        });

    view! {
        <div class="post-comments" data-testid="post-comments">
            <h3>{move || tr("post.comments")}</h3>
            <Show
                when=move || loading.get() && comments.get().is_empty()
                fallback=|| view! { <></> }
            >
                <p class="hint" role="status">
                    {move || tr("common.loading")}
                </p>
            </Show>
            <Show when=move || load_error.get().is_some() fallback=|| view! { <></> }>
                <div class="list-error">
                    <p class="error" role="alert">
                        {move || {
                            load_error.get().map(|err| err.message()).unwrap_or_default()
                        }}
                    </p>
                    <button type="button" class="btn btn-small" on:click=move |_| reload.run(())>
                        {move || tr("common.retry")}
                    </button>
                </div>
            </Show>
            <Show
                when=move || {
                    !loading.get() && load_error.get().is_none() && comments.get().is_empty()
                }
                fallback=|| view! { <></> }
            >
                <p class="hint">{move || tr("post.comments_empty")}</p>
            </Show>
            <Show when=move || action_error.get().is_some() fallback=|| view! { <></> }>
                <p class="error" role="alert">
                    {move || action_error.get().map(|err| err.message()).unwrap_or_default()}
                </p>
            </Show>

            <div class="comment-list">
                <For
                    each=move || grouped(&comments.get())
                    key=|(comment, replies)| {
                        // Include update markers so an edited comment
                        // or a new/changed reply re-renders its row
                        // instead of reusing the keyed view.
                        let mut key = format!("{}:{}", comment.id, comment.updated_at);
                        for reply in replies {
                            key.push_str(&format!(":{}:{}", reply.id, reply.updated_at));
                        }
                        key
                    }
                    let:group
                >
                    {
                        let (comment, replies) = group;
                        view! {
                            <CommentRow
                                comment=comment
                                session_user=session
                                reply_to=reply_to
                                reply_draft=reply_draft
                                editing=editing
                                edit_draft=edit_draft
                                confirming_delete=confirming_delete
                                busy=busy
                                mutate=mutate
                                is_reply=false
                            />
                            <For each=move || replies.clone() key=|c| c.id.clone() let:reply>
                                <CommentRow
                                    comment=reply
                                    session_user=session
                                    reply_to=reply_to
                                    reply_draft=reply_draft
                                    editing=editing
                                    edit_draft=edit_draft
                                    confirming_delete=confirming_delete
                                    busy=busy
                                    mutate=mutate
                                    is_reply=true
                                />
                            </For>
                        }
                    }
                </For>
            </div>

            <LoadMore
                has_more=has_more
                loading=loading
                has_items=has_items
                on_load_more=Callback::new(move |()| load.run(true))
                test_id="comments-load-more"
            />
            <Show
                when=move || resolved.get() && session.get().is_none()
                fallback=|| view! { <></> }
            >
                <SignInPrompt message_key="auth.sign_in_to_comment" />
            </Show>
            <Show
                when=move || !resolved.get() || session.get().is_some()
                fallback=|| view! { <></> }
            >
            <div class="comment-composer">
                <textarea
                    rows="2"
                    dir="auto"
                    data-testid="comment-composer-input"
                    aria-label=move || tr("post.comment_placeholder")
                    placeholder=move || tr("post.comment_placeholder")
                    prop:value=move || draft.get()
                    on:input=move |ev| draft.set(event_target_value(&ev))
                ></textarea>
                <button
                    type="button"
                    class="btn btn-primary btn-small"
                    data-testid="comment-submit"
                    disabled=move || submitting.get() || draft.get().trim().is_empty()
                    on:click=submit_new
                >
                    {move || tr("post.comment_submit")}
                </button>
            </div>
            </Show>
        </div>
    }
}

/// One comment mutation, run through the shared busy/error path.
#[derive(Clone)]
enum Mutation {
    Reply(String),
    Edit(String),
    Delete,
}

/// Top-level comments with their replies, in server order.
fn grouped(comments: &[PostCommentItem]) -> Vec<(PostCommentItem, Vec<PostCommentItem>)> {
    top_level(comments)
        .into_iter()
        .map(|comment| {
            let replies = replies_of(comments, &comment.id);
            (comment, replies)
        })
        .collect()
}

/// Top-level comments in server order. Replies whose parent is
/// missing (deleted parent) render top-level rather than vanish.
fn top_level(comments: &[PostCommentItem]) -> Vec<PostCommentItem> {
    let ids: Vec<&str> = comments.iter().map(|comment| comment.id.as_str()).collect();
    comments
        .iter()
        .filter(|comment| match &comment.parent_comment_id {
            None => true,
            Some(parent) => !ids.contains(&parent.as_str()),
        })
        .cloned()
        .collect()
}

fn replies_of(comments: &[PostCommentItem], parent_id: &str) -> Vec<PostCommentItem> {
    comments
        .iter()
        .filter(|comment| comment.parent_comment_id.as_deref() == Some(parent_id))
        .cloned()
        .collect()
}

/// One comment row: identity, relative time, body, reactions, and
/// reply/edit/delete affordances per authorization (author or
/// admin, matching the server).
#[component]
fn CommentRow(
    comment: PostCommentItem,
    session_user: RwSignal<Option<crate::api::UserProfile>>,
    reply_to: RwSignal<Option<String>>,
    reply_draft: RwSignal<String>,
    editing: RwSignal<Option<String>>,
    edit_draft: RwSignal<String>,
    confirming_delete: RwSignal<Option<String>>,
    busy: RwSignal<Option<String>>,
    mutate: Callback<(String, Mutation)>,
    is_reply: bool,
) -> impl IntoView {
    let comment_id = StoredValue::new(comment.id.clone());
    let reaction_count = crate::api::ReactionCountItem::total(&comment.reactions);
    let author_id = comment.author_id.clone();
    let is_mine = Signal::derive(move || {
        session_user
            .get()
            .is_some_and(|user| user.id == author_id || user.role.eq_ignore_ascii_case("admin"))
    });
    let is_busy = move || busy.get().as_deref() == Some(comment_id.get_value().as_str());
    let body_for_edit = comment.body.clone();

    view! {
        <article
            class="post-comment"
            class:post-comment-reply=is_reply
            data-testid="post-comment"
        >
            <header class="feed-card-header">
                <div>
                    {match comment.author_avatar_url.clone() {
                        Some(url) => view! {
                            <PersonIdentity
                                user_id=comment.author_id.clone()
                                name=comment.author_name.clone()
                                avatar_url=url
                            />
                        }
                        .into_any(),
                        None => view! {
                            <PersonIdentity
                                user_id=comment.author_id.clone()
                                name=comment.author_name.clone()
                            />
                        }
                        .into_any(),
                    }}
                    <p class="feed-meta">
                        <time title=format_datetime_ms(comment.created_at)>
                            {format_relative_now_ms(comment.created_at)}
                        </time>
                        {comment
                            .edited_at
                            .map(|_| {
                                view! {
                                    {" · "}
                                    {move || tr("post.comment_edited")}
                                }
                            })}
                    </p>
                </div>
            </header>
            <Show
                when=move || editing.get().as_deref() != Some(comment_id.get_value().as_str())
                fallback=move || {
                    view! {
                        <div class="comment-edit">
                            <textarea
                                rows="2"
                                dir="auto"
                                data-testid="comment-edit-input"
                                aria-label=move || tr("common.edit")
                                prop:value=move || edit_draft.get()
                                on:input=move |ev| edit_draft.set(event_target_value(&ev))
                            ></textarea>
                            <div class="row-actions">
                                <button
                                    type="button"
                                    class="btn btn-primary btn-small"
                                    data-testid="comment-edit-save"
                                    disabled=move || {
                                        is_busy() || edit_draft.get().trim().is_empty()
                                    }
                                    on:click=move |_| {
                                        mutate
                                            .run((
                                                comment_id.get_value(),
                                                Mutation::Edit(edit_draft.get().trim().to_string()),
                                            ))
                                    }
                                >
                                    {move || tr("common.save")}
                                </button>
                                <button
                                    type="button"
                                    class="btn btn-small"
                                    disabled=is_busy
                                    on:click=move |_| editing.set(None)
                                >
                                    {move || tr("common.cancel")}
                                </button>
                            </div>
                        </div>
                    }
                }
            >
                <p class="feed-post-body" dir="auto">
                    {comment.body.clone()}
                </p>
            </Show>
            <div class="feed-card-actions">
                <ReactionControl
                    target_kind="post_comment"
                    target_id=comment.id.clone()
                    initial_count=reaction_count
                    initial_my_reaction=comment.my_reaction.clone()
                />
                <Show when=move || !is_reply fallback=|| view! { <></> }>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="comment-reply-open"
                        disabled=is_busy
                        on:click=move |_| {
                            reply_draft.set(String::new());
                            reply_to.set(Some(comment_id.get_value()));
                        }
                    >
                        {move || tr("post.comment_reply")}
                    </button>
                </Show>
                <Show when=move || !is_mine.get() fallback=|| view! { <></> }>
                    <ReportButton
                        target_kind="post_comment".to_string()
                        target_id=comment_id.get_value()
                    />
                </Show>
                <Show when=move || is_mine.get() fallback=|| view! { <></> }>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="comment-edit"
                        disabled=is_busy
                        on:click={
                            let body = body_for_edit.clone();
                            move |_| {
                                edit_draft.set(body.clone());
                                editing.set(Some(comment_id.get_value()));
                            }
                        }
                    >
                        {move || tr("common.edit")}
                    </button>
                    <Show
                        when=move || {
                            confirming_delete.get().as_deref()
                                != Some(comment_id.get_value().as_str())
                        }
                        fallback=move || {
                            view! {
                                <span class="comment-delete-confirm">
                                    {move || tr("post.comment_delete_confirm")}
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        data-testid="comment-delete-confirm"
                                        disabled=is_busy
                                        on:click=move |_| {
                                            mutate.run((comment_id.get_value(), Mutation::Delete))
                                        }
                                    >
                                        {move || tr("common.delete")}
                                    </button>
                                    <button
                                        type="button"
                                        class="btn btn-small"
                                        disabled=is_busy
                                        on:click=move |_| confirming_delete.set(None)
                                    >
                                        {move || tr("common.cancel")}
                                    </button>
                                </span>
                            }
                        }
                    >
                        <button
                            type="button"
                            class="btn btn-small"
                            data-testid="comment-delete"
                            disabled=is_busy
                            on:click=move |_| {
                                confirming_delete.set(Some(comment_id.get_value()))
                            }
                        >
                            {move || tr("common.delete")}
                        </button>
                    </Show>
                </Show>
            </div>
            <Show
                when=move || reply_to.get().as_deref() == Some(comment_id.get_value().as_str())
                fallback=|| view! { <></> }
            >
                <div class="comment-composer">
                    <textarea
                        rows="2"
                        dir="auto"
                        data-testid="comment-reply-input"
                        aria-label=move || tr("post.comment_reply_placeholder")
                        placeholder=move || tr("post.comment_reply_placeholder")
                        prop:value=move || reply_draft.get()
                        on:input=move |ev| reply_draft.set(event_target_value(&ev))
                    ></textarea>
                    <div class="row-actions">
                        <button
                            type="button"
                            class="btn btn-primary btn-small"
                            data-testid="comment-reply-submit"
                            disabled=move || is_busy() || reply_draft.get().trim().is_empty()
                            on:click=move |_| {
                                mutate
                                    .run((
                                        comment_id.get_value(),
                                        Mutation::Reply(reply_draft.get().trim().to_string()),
                                    ))
                            }
                        >
                            {move || tr("post.comment_reply")}
                        </button>
                        <button
                            type="button"
                            class="btn btn-small"
                            disabled=is_busy
                            on:click=move |_| reply_to.set(None)
                        >
                            {move || tr("common.cancel")}
                        </button>
                    </div>
                </div>
            </Show>
        </article>
    }
}

/// Post edit/delete/report actions (§2.6): edit and delete for
/// the author (or an admin, matching the server), report for
/// other signed-in users, nothing for anonymous visitors.
/// `on_changed` receives the new body after an edit, or `None`
/// after deletion, so the owning card/page updates in place.
#[component]
pub fn PostActions(
    post_id: String,
    author_id: String,
    body: String,
    #[prop(into)] on_changed: Callback<Option<String>>,
) -> impl IntoView {
    let session = use_session();
    let resolved = use_session_resolved();
    let editing: RwSignal<bool> = RwSignal::new(false);
    let draft: RwSignal<String> = RwSignal::new(body.clone());
    let confirming: RwSignal<bool> = RwSignal::new(false);
    let pending: RwSignal<bool> = RwSignal::new(false);
    let error: RwSignal<Option<ApiError>> = RwSignal::new(None);
    let post_id = StoredValue::new(post_id);
    let author_id = StoredValue::new(author_id);
    let is_mine = Signal::derive(move || {
        session.get().is_some_and(|user| {
            user.id == author_id.get_value() || user.role.eq_ignore_ascii_case("admin")
        })
    });
    let signed_in = Signal::derive(move || resolved.get() && session.get().is_some());

    let save = move |_| {
        let text = draft.get();
        if text.trim().is_empty() || pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            match update_post(&post_id.get_value(), text.trim()).await {
                Ok(updated) => {
                    editing.set(false);
                    on_changed.run(Some(updated.body));
                }
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    };
    let remove = move |_| {
        if pending.get() {
            return;
        }
        pending.set(true);
        error.set(None);
        spawn_local(async move {
            match delete_post(&post_id.get_value()).await {
                Ok(()) => on_changed.run(None),
                Err(err) => error.set(Some(err)),
            }
            pending.set(false);
        });
    };

    view! {
        <span class="post-actions" data-testid="post-actions">
            <Show when=move || signed_in.get() && is_mine.get() fallback=|| view! { <></> }>
                <button
                    type="button"
                    class="btn btn-small"
                    data-testid="post-edit"
                    disabled=move || pending.get()
                    on:click=move |_| editing.update(|open| *open = !*open)
                >
                    {move || tr("common.edit")}
                </button>
                <Show when=move || !confirming.get() fallback=|| view! { <></> }>
                    <button
                        type="button"
                        class="btn btn-small"
                        data-testid="post-delete"
                        disabled=move || pending.get()
                        on:click=move |_| confirming.set(true)
                    >
                        {move || tr("common.delete")}
                    </button>
                </Show>
                <Show when=move || confirming.get() fallback=|| view! { <></> }>
                    <span class="comment-delete-confirm">
                        {move || tr("post.delete_confirm")}
                        <button
                            type="button"
                            class="btn btn-small btn-danger"
                            data-testid="post-delete-confirm"
                            disabled=move || pending.get()
                            on:click=remove
                        >
                            {move || tr("common.delete")}
                        </button>
                        <button
                            type="button"
                            class="btn btn-small"
                            disabled=move || pending.get()
                            on:click=move |_| confirming.set(false)
                        >
                            {move || tr("common.cancel")}
                        </button>
                    </span>
                </Show>
            </Show>
            <Show when=move || signed_in.get() && !is_mine.get() fallback=|| view! { <></> }>
                <ReportButton
                    target_kind="post".to_string()
                    target_id=post_id.get_value()
                />
            </Show>
            <Show when=move || editing.get() fallback=|| view! { <></> }>
                <span class="comment-edit post-edit-form">
                    <textarea
                        rows="3"
                        dir="auto"
                        data-testid="post-edit-input"
                        aria-label=move || tr("common.edit")
                        maxlength=POST_BODY_MAX_CHARS.to_string()
                        prop:value=move || draft.get()
                        on:input=move |ev| draft.set(event_target_value(&ev))
                    ></textarea>
                    <span class="row-actions">
                        <button
                            type="button"
                            class="btn btn-primary btn-small"
                            data-testid="post-edit-save"
                            disabled=move || pending.get() || draft.get().trim().is_empty()
                            on:click=save
                        >
                            {move || tr("common.save")}
                        </button>
                        <button
                            type="button"
                            class="btn btn-small"
                            disabled=move || pending.get()
                            on:click=move |_| editing.set(false)
                        >
                            {move || tr("common.cancel")}
                        </button>
                    </span>
                </span>
            </Show>
            <Show when=move || error.get().is_some() fallback=|| view! { <></> }>
                <span class="error" role="alert">
                    {move || error.get().map(|err| err.message()).unwrap_or_default()}
                </span>
            </Show>
        </span>
    }
}

/// Comment-count label for card actions.
pub fn comment_count_label(count: i64) -> String {
    tr_params("post.comment_count", &[("count", &count.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_cover_names_and_fallbacks() {
        assert_eq!(initials_for_name("Abdallah Aboudeif"), "AA");
        assert_eq!(initials_for_name("  sara  "), "S");
        assert_eq!(initials_for_name("عبد الله"), "عا");
        assert_eq!(initials_for_name(""), "?");
        assert_eq!(initials_for_name("---"), "?");
    }

    #[test]
    fn file_icons_and_badges_follow_the_extension() {
        assert_eq!(file_icon_kind("report.PDF"), "file");
        assert_eq!(file_icon_kind("photo.jpg"), "image");
        assert_eq!(file_icon_kind("track.flac"), "audio");
        assert_eq!(file_icon_kind("clip.webm"), "video");
        assert_eq!(file_icon_kind("README"), "file");
        assert_eq!(file_type_badge("report.pdf"), "PDF");
        assert_eq!(file_type_badge("archive.tar.gz"), "GZ");
        // The no-extension badge and the sharing labels go through
        // `tr`, which needs the locale context a component
        // provides; they are covered by the locale-key audit and
        // the Playwright feed spec instead of host unit tests.
    }
}
