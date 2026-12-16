//! Shared design-system state components (§2.3): loading
//! skeleton, empty, error-with-retry, load-more / end-of-list,
//! and the anonymous sign-in prompt. Every list and detail
//! surface uses these instead of one-off hint/error markup, so
//! states look and behave identically everywhere.

use leptos::prelude::*;

use crate::api::ApiError;
use crate::components::icons::Icon;
use crate::i18n::tr;

/// Skeleton placeholder while a list/detail loads. Announced as
/// a status; the bars themselves are decorative.
#[component]
pub fn LoadingState(#[prop(optional)] test_id: Option<&'static str>) -> impl IntoView {
    view! {
        <div
            class="state-loading"
            role="status"
            aria-label=move || tr("common.loading")
            data-testid=test_id.unwrap_or("state-loading")
        >
            <span class="skeleton skeleton-line skeleton-line-wide" aria-hidden="true"></span>
            <span class="skeleton skeleton-line" aria-hidden="true"></span>
            <span class="skeleton skeleton-line skeleton-line-narrow" aria-hidden="true"></span>
            <span class="visually-hidden">{move || tr("common.loading")}</span>
        </div>
    }
}

/// Empty state with an icon and one localized sentence. The
/// message key is passed by the caller so each surface explains
/// its own emptiness (and, where useful, the next action is a
/// sibling control, never a dead end).
#[component]
pub fn EmptyState(
    message_key: &'static str,
    #[prop(optional)] icon: Option<&'static str>,
    #[prop(optional)] test_id: Option<&'static str>,
) -> impl IntoView {
    view! {
        <div class="empty-state-card" data-testid=test_id.unwrap_or("state-empty")>
            <Icon kind=icon.unwrap_or("activity") />
            <p>{move || tr(message_key)}</p>
        </div>
    }
}

/// Error state: localized message from the API error code plus
/// a working retry.
#[component]
pub fn ErrorState(
    error: ApiError,
    #[prop(into)] on_retry: Callback<()>,
    #[prop(optional)] test_id: Option<&'static str>,
) -> impl IntoView {
    let message = error.message();
    view! {
        <div class="list-error" data-testid=test_id.unwrap_or("state-error")>
            <p class="error" role="alert">{message}</p>
            <button
                type="button"
                class="btn btn-small"
                data-testid="state-retry"
                on:click=move |_| on_retry.run(())
            >
                {move || tr("common.retry")}
            </button>
        </div>
    }
}

/// Load-more button for cursor lists, with the end-of-list
/// state once the cursor is exhausted. Renders nothing while
/// the first page is still loading (the caller shows
/// [`LoadingState`]); `has_items` distinguishes "empty" (the
/// caller's empty state) from "end of a non-empty list".
#[component]
pub fn LoadMore(
    has_more: RwSignal<bool>,
    loading: RwSignal<bool>,
    has_items: RwSignal<bool>,
    #[prop(into)] on_load_more: Callback<()>,
    #[prop(optional)] test_id: Option<&'static str>,
) -> impl IntoView {
    view! {
        <Show when=move || has_more.get() fallback=|| view! { <></> }>
            <button
                type="button"
                class="btn load-more-btn"
                data-testid=test_id.unwrap_or("load-more")
                disabled=move || loading.get()
                aria-busy=move || loading.get().to_string()
                on:click=move |_| on_load_more.run(())
            >
                {move || {
                    tr(if loading.get() {
                        "common.loading"
                    } else {
                        "feed.load_more"
                    })
                }}
            </button>
        </Show>
        <Show
            when=move || !has_more.get() && has_items.get() && !loading.get()
            fallback=|| view! { <></> }
        >
            <p class="hint end-of-list" role="status" data-testid="end-of-list">
                {move || tr("common.end_of_list")}
            </p>
        </Show>
    }
}

/// Anonymous prompt replacing a mutation control (composer,
/// follow, join, comment…): explains sign-in is needed and
/// links to it, instead of a control that would only fail.
#[component]
pub fn SignInPrompt(
    message_key: &'static str,
    #[prop(optional)] test_id: Option<&'static str>,
) -> impl IntoView {
    view! {
        <div class="sign-in-prompt" data-testid=test_id.unwrap_or("sign-in-prompt")>
            <p>{move || tr(message_key)}</p>
            <a class="btn btn-primary btn-small" href="/login" data-testid="sign-in-prompt-link">
                {move || tr("nav.login")}
            </a>
            <a class="btn btn-small" href="/register">
                {move || tr("auth.register.title")}
            </a>
        </div>
    }
}
