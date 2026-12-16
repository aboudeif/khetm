//! Khetm web UI — Leptos 0.8 CSR single-page app (Stream 7).
//!
//! Routes (doc 03 §5, D4 = Leptos):
//! `/` and `/home` home feed (landing page for authenticated
//! users; easily reversible), `/files` file browser (My Files), `/trash`, `/images`, `/music`,
//! `/videos`, `/activity`, `/settings`, `/live` (+ `/:id`), `/debates` (+ `/:id`),
//! `/contributions` (+ `/:id`),
//! `/login`, `/register`,
//! `/s/{token}` share preview. The shell fetches the session once
//! (`GET /api/v1/auth/session` + `GET /api/v1/me`). Anonymous
//! visitors may browse public content (Wave 1 anonymous Public
//! read): the Wall, search, posts, content pages, libraries,
//! profiles, live, debates and contributions render read-only
//! with sign-in prompts for mutations. Private routes (My Files,
//! settings, notifications, moderation, …) redirect anonymous
//! visitors to `/login` once the session probe resolves; share
//! preview and auth pages render without the shell.

mod api;
mod click_outside;
mod components;
mod constants;
mod dom;
mod format;
mod i18n;
mod pages;
mod theme;
mod tus;
mod upload_manager;

use leptos::prelude::*;
use leptos_router::components::{Outlet, ParentRoute, Route, Router, Routes};
use leptos_router::hooks::{use_location, use_navigate};
use leptos_router::path;
use wasm_bindgen_futures::spawn_local;

use crate::api::{apply_server_preferences, load_session, provide_session};
use crate::components::music_player::provide_audio_player;
use crate::components::nav::{Nav, provide_storage_refresh};
use crate::components::search::provide_current_folder;
use crate::components::upload_zone::{UploadsPanel, provide_uploads};
use crate::i18n::{provide_locale, tr, use_locale};
use crate::theme::{provide_theme, use_theme};
use pages::activity_page::ActivityPage;
use pages::auth::{LoginPage, RegisterPage};
use pages::content::ContentPage;
use pages::contributions::{ContributionDetailPage, ContributionsPage};
use pages::dashboard::DashboardPage;
use pages::debates::{DebateDetailPage, DebatesPage};
use pages::feed::{HomePage, PostPage, SearchPage};
use pages::files::{
    DocumentsPage, FavoritesPage, FilesPage, FolderPage, RecentPage, SharedPage, TrashPage,
};
use pages::images::ImagesPage;
use pages::libraries::{LibrariesPage, LibraryPage};
use pages::live::{LiveDetailPage, LivePage};
use pages::moderation::{AppealsPage, ModerationPage, MyReportsPage};
use pages::music::MusicPage;
use pages::notifications::NotificationsPage;
use pages::profile::{FollowersPage, FollowingPage, ProfilePage};
use pages::settings::SettingsPage;
use pages::share_preview::SharePreviewPage;
use pages::shares_page::SharesPage;
use pages::videos::VideosPage;

/// Route prefixes an anonymous visitor may browse read-only
/// (public content only; the backend enforces visibility).
const PUBLIC_ROUTE_PREFIXES: [&str; 11] = [
    "/home",
    "/search",
    "/posts/",
    "/content/",
    "/libraries",
    "/users/",
    "/live",
    "/debates",
    "/contributions",
    "/s/",
    "/login",
];

fn is_public_route(path: &str) -> bool {
    path == "/"
        || PUBLIC_ROUTE_PREFIXES
            .iter()
            .any(|prefix| path == *prefix || path.starts_with(prefix))
}

/// App shell: nav + outlet. The session probe distinguishes
/// "unknown yet" from "known anonymous": public routes render
/// for everyone, private routes redirect only a known-anonymous
/// visitor to `/login`. The typed profile also carries the
/// server locale/theme, which overwrite the localStorage
/// fallback here (STARTUP-LOAD, decision D-05).
#[component]
fn Shell() -> impl IntoView {
    let session = crate::api::use_session();
    let resolved = crate::api::use_session_resolved();
    let locale = use_locale();
    let theme = use_theme();
    let navigate = use_navigate();
    let location = use_location();
    spawn_local(async move {
        match load_session().await {
            Ok(user) => {
                apply_server_preferences(locale, theme, &user);
                session.set(Some(user));
            }
            Err(_) => {
                session.set(None);
            }
        }
        resolved.set(true);
    });
    Effect::new(move |_| {
        let path = location.pathname.get();
        if resolved.get() && session.get().is_none() && !is_public_route(&path) {
            navigate("/login", Default::default());
        }
    });
    view! {
        <div class="app-shell">
            <a class="skip-link" href="#main-content">
                {move || tr("common.skip_to_content")}
            </a>
            <Nav />
            <main class="page" id="main-content" tabindex="-1">
                <Outlet />
            </main>
            <UploadsPanel />
        </div>
    }
}

/// Not-found page.
#[component]
fn NotFoundPage() -> impl IntoView {
    view! {
        <main class="page" data-testid="not-found-page">
            <h1>{move || tr("not_found.title")}</h1>
            <p>{move || tr("not_found.body")}</p>
            <a class="btn" href="/home">{move || tr("not_found.home")}</a>
        </main>
    }
}

#[component]
fn App() -> impl IntoView {
    provide_locale();
    provide_theme();
    provide_session();
    provide_current_folder();
    provide_storage_refresh();
    provide_uploads();
    provide_audio_player();
    view! {
        <Router>
            <Routes fallback=|| view! { <NotFoundPage /> }>
                <ParentRoute path=path!("/") view=Shell>
                    <Route path=path!("") view=HomePage />
                    <Route path=path!("files") view=FilesPage />
                    <Route path=path!("folders/:id") view=FolderPage />
                    <Route path=path!("recent") view=RecentPage />
                    <Route path=path!("shared-with-me") view=SharedPage />
                    <Route path=path!("documents") view=DocumentsPage />
                    <Route path=path!("shares") view=SharesPage />
                    <Route path=path!("trash") view=TrashPage />
                    <Route path=path!("favorites") view=FavoritesPage />
                    <Route path=path!("images") view=ImagesPage />
                    <Route path=path!("music") view=MusicPage />
                    <Route path=path!("videos") view=VideosPage />
                    <Route path=path!("activity") view=ActivityPage />
                    <Route path=path!("dashboard") view=DashboardPage />
                    <Route path=path!("settings") view=SettingsPage />
                    <Route path=path!("home") view=HomePage />
                    <Route path=path!("search") view=SearchPage />
                    <Route path=path!("posts/:id") view=PostPage />
                    <Route path=path!("content/:id") view=ContentPage />
                    <Route path=path!("libraries") view=LibrariesPage />
                    <Route path=path!("libraries/:id") view=LibraryPage />
                    <Route path=path!("users/:id") view=ProfilePage />
                    <Route path=path!("users/:id/followers") view=FollowersPage />
                    <Route path=path!("me/following") view=FollowingPage />
                    <Route path=path!("live") view=LivePage />
                    <Route path=path!("live/:id") view=LiveDetailPage />
                    <Route path=path!("debates") view=DebatesPage />
                    <Route path=path!("debates/:id") view=DebateDetailPage />
                    <Route path=path!("contributions") view=ContributionsPage />
                    <Route path=path!("contributions/:id") view=ContributionDetailPage />
                    <Route path=path!("notifications") view=NotificationsPage />
                    <Route path=path!("moderation") view=ModerationPage />
                    <Route path=path!("reports") view=MyReportsPage />
                    <Route path=path!("appeals") view=AppealsPage />
                </ParentRoute>
                <Route path=path!("login") view=LoginPage />
                <Route path=path!("register") view=RegisterPage />
                <Route path=path!("s/:token") view=SharePreviewPage />
            </Routes>
        </Router>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(|| view! { <App /> });
}

#[cfg(test)]
mod tests {
    use super::is_public_route;

    #[test]
    fn public_routes_browse_anonymously_private_routes_do_not() {
        for path in [
            "/",
            "/home",
            "/search",
            "/posts/abc",
            "/content/abc",
            "/libraries",
            "/libraries/abc",
            "/users/abc",
            "/users/abc/followers",
            "/live",
            "/live/abc",
            "/debates",
            "/debates/abc",
            "/contributions",
            "/contributions/abc",
        ] {
            assert!(is_public_route(path), "{path} should be public");
        }
        for path in [
            "/files",
            "/folders/abc",
            "/settings",
            "/dashboard",
            "/notifications",
            "/moderation",
            "/reports",
            "/appeals",
            "/me/following",
            "/trash",
            "/activity",
        ] {
            assert!(!is_public_route(path), "{path} should require sign-in");
        }
    }
}
