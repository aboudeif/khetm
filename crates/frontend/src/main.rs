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

use leptos::prelude::*;
use leptos_router::components::{Outlet, ParentRoute, Route, Router, Routes};
use leptos_router::hooks::{use_location, use_navigate};
use leptos_router::path;
use wasm_bindgen_futures::spawn_local;

use open_drive_frontend::api::{apply_server_preferences, load_session, provide_session};
use open_drive_frontend::components::music_player::provide_audio_player;
use open_drive_frontend::components::nav::{Nav, provide_storage_refresh};
use open_drive_frontend::components::search::provide_current_folder;
use open_drive_frontend::components::upload_zone::{UploadsPanel, provide_uploads};
use open_drive_frontend::i18n::{provide_locale, tr, use_locale};
use open_drive_frontend::pages::activity_page::ActivityPage;
use open_drive_frontend::pages::auth::{LoginPage, RegisterPage};
use open_drive_frontend::pages::content::ContentPage;
use open_drive_frontend::pages::contributions::{ContributionDetailPage, ContributionsPage};
use open_drive_frontend::pages::dashboard::DashboardPage;
use open_drive_frontend::pages::debates::{DebateDetailPage, DebatesPage};
use open_drive_frontend::pages::feed::{HomePage, PostPage, SearchPage};
use open_drive_frontend::pages::files::{
    DocumentsPage, FavoritesPage, FilesPage, FolderPage, RecentPage, SharedPage, TrashPage,
};
use open_drive_frontend::pages::images::ImagesPage;
use open_drive_frontend::pages::libraries::{LibrariesPage, LibraryPage};
use open_drive_frontend::pages::live::{LiveDetailPage, LivePage};
use open_drive_frontend::pages::moderation::{AppealsPage, ModerationPage, MyReportsPage};
use open_drive_frontend::pages::music::MusicPage;
use open_drive_frontend::pages::notifications::NotificationsPage;
use open_drive_frontend::pages::profile::{FollowersPage, FollowingPage, ProfilePage};
use open_drive_frontend::pages::settings::SettingsPage;
use open_drive_frontend::pages::share_preview::SharePreviewPage;
use open_drive_frontend::pages::shares_page::SharesPage;
use open_drive_frontend::pages::videos::VideosPage;
use open_drive_frontend::theme::{provide_theme, use_theme};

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
    let session = open_drive_frontend::api::use_session();
    let resolved = open_drive_frontend::api::use_session_resolved();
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
            <Routes fallback=|| view! { <NotFoundPage /> }.into_any()>
                <ParentRoute path=path!("/") view=Shell>
                    <Route path=path!("") view=|| view! { <HomePage /> }.into_any() />
                    <Route path=path!("files") view=|| view! { <FilesPage /> }.into_any() />
                    <Route path=path!("folders/:id") view=|| view! { <FolderPage /> }.into_any() />
                    <Route path=path!("recent") view=|| view! { <RecentPage /> }.into_any() />
                    <Route path=path!("shared-with-me") view=|| view! { <SharedPage /> }.into_any() />
                    <Route path=path!("documents") view=|| view! { <DocumentsPage /> }.into_any() />
                    <Route path=path!("shares") view=|| view! { <SharesPage /> }.into_any() />
                    <Route path=path!("trash") view=|| view! { <TrashPage /> }.into_any() />
                    <Route path=path!("favorites") view=|| view! { <FavoritesPage /> }.into_any() />
                    <Route path=path!("images") view=|| view! { <ImagesPage /> }.into_any() />
                    <Route path=path!("music") view=|| view! { <MusicPage /> }.into_any() />
                    <Route path=path!("videos") view=|| view! { <VideosPage /> }.into_any() />
                    <Route path=path!("activity") view=|| view! { <ActivityPage /> }.into_any() />
                    <Route path=path!("dashboard") view=|| view! { <DashboardPage /> }.into_any() />
                    <Route path=path!("settings") view=|| view! { <SettingsPage /> }.into_any() />
                    <Route path=path!("home") view=|| view! { <HomePage /> }.into_any() />
                    <Route path=path!("search") view=|| view! { <SearchPage /> }.into_any() />
                    <Route path=path!("posts/:id") view=|| view! { <PostPage /> }.into_any() />
                    <Route path=path!("content/:id") view=|| view! { <ContentPage /> }.into_any() />
                    <Route path=path!("libraries") view=|| view! { <LibrariesPage /> }.into_any() />
                    <Route path=path!("libraries/:id") view=|| view! { <LibraryPage /> }.into_any() />
                    <Route path=path!("users/:id") view=|| view! { <ProfilePage /> }.into_any() />
                    <Route path=path!("users/:id/followers") view=|| view! { <FollowersPage /> }.into_any() />
                    <Route path=path!("me/following") view=|| view! { <FollowingPage /> }.into_any() />
                    <Route path=path!("live") view=|| view! { <LivePage /> }.into_any() />
                    <Route path=path!("live/:id") view=|| view! { <LiveDetailPage /> }.into_any() />
                    <Route path=path!("debates") view=|| view! { <DebatesPage /> }.into_any() />
                    <Route path=path!("debates/:id") view=|| view! { <DebateDetailPage /> }.into_any() />
                    <Route path=path!("contributions") view=|| view! { <ContributionsPage /> }.into_any() />
                    <Route path=path!("contributions/:id") view=|| view! { <ContributionDetailPage /> }.into_any() />
                    <Route path=path!("notifications") view=|| view! { <NotificationsPage /> }.into_any() />
                    <Route path=path!("moderation") view=|| view! { <ModerationPage /> }.into_any() />
                    <Route path=path!("reports") view=|| view! { <MyReportsPage /> }.into_any() />
                    <Route path=path!("appeals") view=|| view! { <AppealsPage /> }.into_any() />
                </ParentRoute>
                <Route path=path!("login") view=|| view! { <LoginPage /> }.into_any() />
                <Route path=path!("register") view=|| view! { <RegisterPage /> }.into_any() />
                <Route path=path!("s/:token") view=|| view! { <SharePreviewPage /> }.into_any() />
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
