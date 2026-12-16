//! Router construction (doc 03 §5).
//!
//! A single API mount under `/api/v1` (Phase 1, Batch 6 deleted the
//! legacy `/v1` mount — atomic cutover, no alias, decision D-01):
//! the files/auth resources are the renamed ones
//! (`routes::files::routes_api_v1`, `routes::auth_api::routes_api_v1`:
//! `/nodes`, `/folders`, `/trash`, `/me`, `GET /auth/session`, the
//! `/files/{id}/download` alias) plus the `/api/v1`-only routes
//! (`routes::api_v1`: node move/path, single activity event, own
//! shares list) and the unchanged resources at their existing paths
//! (favorites, tus, comments, activity, shares, compression, media,
//! search), layered with the [`envelope::api_envelope`] middleware,
//! which re-wraps JSON bodies in the `{data, meta}` / `{error}`
//! envelope (Phase 1 item 1.1).
//!
//! The public share-embed routes (`/s/{token}/preview`,
//! `/s/{token}/content`) live outside the prefix and are registered
//! at the top level. A request to any former `/v1…` path answers 404
//! with the standard error body (`legacy_v1_gone`), never the SPA
//! fallback. The auth middleware (permissive: it only inserts
//! `CurrentUser` when a valid credential is present) layers over the
//! whole router; dynamic per-key CORS and the app-wide security
//! headers wrap everything, including the static frontend fallback.
//! No fake/stub handlers are registered — an unimplemented route must
//! 404, never pretend to work.

use axum::Router;
use axum::http::StatusCode;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::IntoResponse;
use axum::routing::{any, get};
use serde_json::json;
use tower_http::services::{ServeDir, ServeFile};

use crate::state::AppState;

/// Build the application router from shared state.
///
/// The single `/api/v1` mount uses the renamed files/auth routers
/// plus the unchanged modules, the `/api/v1`-only routes, and the
/// envelope middleware. Former `/v1…` paths answer 404 from
/// [`legacy_v1_gone`] instead of falling through to the SPA fallback.
pub fn build_router(state: AppState) -> Router {
    let api_v1 = Router::new()
        .merge(crate::routes::auth_api::routes_api_v1(state.clone()))
        .merge(crate::routes::files::routes_api_v1(state.clone()))
        .merge(crate::routes::favorites::routes(state.clone()))
        .merge(crate::routes::tus::routes(state.clone()))
        .merge(crate::routes::comments::routes(state.clone()))
        .merge(crate::routes::activity::routes(state.clone()))
        .merge(crate::routes::shares::routes(state.clone()))
        .merge(crate::routes::compression::routes(state.clone()))
        .merge(crate::routes::media::routes(state.clone()))
        .merge(crate::routes::notifications::routes(state.clone()))
        .merge(crate::routes::search::routes(state.clone()))
        .merge(crate::routes::api_v1::routes(state.clone()))
        .merge(crate::routes::classifications::routes(state.clone()))
        .merge(crate::routes::playlists::routes(state.clone()))
        .merge(crate::routes::account::routes(state.clone()))
        .merge(crate::routes::libraries::routes(state.clone()))
        .merge(crate::routes::social::routes(state.clone()))
        .merge(crate::routes::posts::routes(state.clone()))
        .merge(crate::routes::feed::routes(state.clone()))
        .merge(crate::routes::discovery::routes(state.clone()))
        .merge(crate::routes::live::routes(state.clone()))
        .merge(crate::routes::debates::routes(state.clone()))
        .merge(crate::routes::contributions::routes(state.clone()))
        .merge(crate::routes::trust::routes(state.clone()))
        .merge(crate::routes::system::routes(state.clone()))
        // CSRF protection (Phase 1, item 1.9) layers on the `/api/v1`
        // mount. It runs after the outer auth middleware (which
        // inserts `CurrentUser`) and before the handlers.
        // Unmatched `/api/v1/*` paths answer 404 with the standard
        // error body (enveloped by the middleware below), never the
        // SPA fallback: a removed or mistyped API path must not return
        // the frontend's `index.html` or the `frontend_not_built`
        // placeholder. This is what makes the Batch 1.5 renames
        // provable — the old `/api/v1/files…` paths 404 instead of
        // falling through. The fallback is registered BEFORE the
        // layers so both middlewares wrap its response too. Layer
        // order (last added runs first): the envelope runs before
        // CSRF, so a CSRF rejection under `/api/v1` is enveloped
        // (`{error: {code: "csrf_failed", …}}`).
        .fallback(api_v1_not_found)
        .layer(from_fn_with_state(
            state.clone(),
            crate::routes::csrf::csrf_middleware,
        ))
        .layer(from_fn_with_state(
            state.clone(),
            crate::routes::auth::root_confinement_middleware,
        ))
        .layer(from_fn(crate::routes::envelope::api_envelope));
    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/metrics", get(metrics))
        // The legacy `/v1` prefix was removed in Phase 1, Batch 6
        // (atomic cutover, no alias). Any former `/v1…` path answers
        // 404 with the standard error body, never the SPA fallback:
        // an old client must get a machine-readable error, not
        // `index.html` (or the `frontend_not_built` placeholder when
        // the frontend is not built). CSRF does not apply here — this
        // route sits outside the `/api/v1` nest.
        .route("/v1", any(legacy_v1_gone))
        .route("/v1/{*path}", any(legacy_v1_gone))
        .nest("/api/v1", api_v1)
        .merge(crate::routes::shares::public_routes(state.clone()))
        // The auth middleware only inserts `CurrentUser` when a valid
        // credential is present and never rejects, so it can sit on the
        // whole router: `/healthz`, public share routes and the static
        // fallback are unaffected.
        .layer(from_fn_with_state(
            state.clone(),
            crate::routes::auth_api::auth_middleware,
        ))
        .with_state(state.clone());

    // Static frontend (Stream 7 builds it). ServeDir serves the built
    // files with Range + ETag support; unknown SPA paths fall back to
    // index.html. When the frontend has not been built yet the server
    // still starts and the fallback answers 503 with a
    // machine-readable code instead of failing startup.
    let dist = state.config.frontend_dist_dir.clone();
    if dist.is_dir() {
        let index = dist.join("index.html");
        let files = ServeDir::new(dist).fallback(ServeFile::new(index));
        router = router.fallback_service(files);
    } else {
        router = router.fallback(placeholder);
    }

    // Outer middleware (search-app-rs.md §2): dynamic per-key CORS,
    // then the app-wide security headers. The share-preview embed sets
    // its own CSP (`frame-ancestors *`) and is exempt from the default
    // (see `middleware.rs`).
    router
        .layer(from_fn_with_state(
            state.clone(),
            crate::middleware::dynamic_cors,
        ))
        .layer(from_fn_with_state(
            state.clone(),
            crate::middleware::security_headers,
        ))
        .layer(from_fn_with_state(state, crate::middleware::observability))
}

/// Fallback for unmatched `/api/v1/*` paths: the standard 404 error
/// (see [`build_router`]).
async fn api_v1_not_found() -> open_drive_core::error::AppError {
    open_drive_core::error::AppError::NotFound
}

/// Handler for any former legacy `/v1…` path: the standard 404 error
/// (see [`build_router`]). The body is the bare standard error
/// (`{"code": "not_found", …}`) — this route sits outside the
/// `/api/v1` nest, so the envelope middleware does not apply.
async fn legacy_v1_gone() -> open_drive_core::error::AppError {
    open_drive_core::error::AppError::NotFound
}

/// Liveness endpoint: `{"status":"ok",...}` with version and
/// environment for smoke tests (§2.23). No secrets, no counts —
/// that is what the authenticated `/metrics` is for.
async fn healthz(axum::extract::State(state): axum::extract::State<AppState>) -> impl IntoResponse {
    (
        StatusCode::OK,
        axum::Json(json!({
            "status": "ok",
            "version": env!("CARGO_PKG_VERSION"),
            "environment": state.config.environment,
        })),
    )
}

/// Prometheus text metrics (§2.23). Disabled (404) unless
/// `KHETM_METRICS_TOKEN` is set; when set, requires
/// `Authorization: Bearer <token>`. Metrics are never served
/// unauthenticated: counts and job state are operational data.
async fn metrics(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    let Some(expected) = &state.config.metrics_token else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let presented = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    // Compare hashes so the comparison time does not depend on how
    // many leading characters match.
    let authorized = presented.is_some_and(|token| {
        open_drive_core::hash::sha256_hex(token.as_bytes())
            == open_drive_core::hash::sha256_hex(expected.as_bytes())
    });
    if !authorized {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    let count = |sql: &'static str| {
        let pool = state.db.pool().clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&pool)
                .await
                .unwrap_or(-1)
        }
    };
    let users = count("SELECT COUNT(*) FROM users WHERE deleted_at IS NULL").await;
    let files = count("SELECT COUNT(*) FROM files WHERE is_deleted = 0").await;
    let libraries = count("SELECT COUNT(*) FROM libraries").await;
    let posts = count("SELECT COUNT(*) FROM posts WHERE deleted_at IS NULL").await;
    let jobs_pending =
        count("SELECT COUNT(*) FROM jobs WHERE status IN ('pending', 'failed')").await;
    let jobs_dead = count("SELECT COUNT(*) FROM jobs WHERE status = 'dead'").await;
    let body = format!(
        "# HELP khetm_uptime_seconds Seconds since process start.\n\
         # TYPE khetm_uptime_seconds gauge\n\
         khetm_uptime_seconds {}\n\
         # HELP khetm_http_requests_total Responses served.\n\
         # TYPE khetm_http_requests_total counter\n\
         khetm_http_requests_total {}\n\
         # HELP khetm_http_errors_total 5xx responses served.\n\
         # TYPE khetm_http_errors_total counter\n\
         khetm_http_errors_total {}\n\
         # HELP khetm_users Active user accounts.\n\
         # TYPE khetm_users gauge\n\
         khetm_users {users}\n\
         # HELP khetm_files Non-trashed files.\n\
         # TYPE khetm_files gauge\n\
         khetm_files {files}\n\
         # HELP khetm_libraries Libraries.\n\
         # TYPE khetm_libraries gauge\n\
         khetm_libraries {libraries}\n\
         # HELP khetm_posts Published posts.\n\
         # TYPE khetm_posts gauge\n\
         khetm_posts {posts}\n\
         # HELP khetm_jobs Jobs by status.\n\
         # TYPE khetm_jobs gauge\n\
         khetm_jobs{{status=\"pending\"}} {jobs_pending}\n\
         khetm_jobs{{status=\"dead\"}} {jobs_dead}\n",
        state.metrics.uptime_secs(),
        state.metrics.requests_total(),
        state.metrics.errors_total(),
    );
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

/// Readiness is deliberately small but checks the dependency needed by
/// every authenticated product route: the database connection pool.
async fn readyz(axum::extract::State(state): axum::extract::State<AppState>) -> impl IntoResponse {
    let dirs_ok = state.config.blob_root.is_dir() && state.config.staging_dir.is_dir();
    match sqlx::query_scalar::<_, i64>("SELECT 1")
        .fetch_one(state.db.pool())
        .await
    {
        Ok(_) if dirs_ok => {
            (StatusCode::OK, axum::Json(json!({ "status": "ready" }))).into_response()
        }
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(json!({ "code": "unavailable" })),
        )
            .into_response(),
    }
}

/// Fallback served at every path when the frontend has not been built
/// yet. Machine-readable only (NFR-C2: no server-rendered UI copy):
/// HTTP 503 with a stable error code the frontend build can detect.
async fn placeholder() -> impl IntoResponse {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        axum::Json(json!({ "code": "frontend_not_built" })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;

    use open_drive_core::config::Config;
    use open_drive_core::db::Db;
    use open_drive_core::storage::LocalBlobStore;
    use sqlx::SqlitePool;

    fn test_state() -> AppState {
        let mut vars = HashMap::new();
        vars.insert(
            "OPEN_DRIVE_SECRET_KEY".to_string(),
            "test-only-secret-key".to_string(),
        );
        let config = Config::from_map(&vars).expect("test config");
        // No real database is needed to build the router; the pool is
        // lazy and never used by the skeleton routes.
        let pool = SqlitePool::connect_lazy("sqlite::memory:").expect("test pool");
        AppState::new(
            Arc::new(config),
            Db::from_pool(pool),
            LocalBlobStore::new(PathBuf::from("/tmp/open-drive-test-blobs")),
        )
    }

    #[tokio::test]
    async fn healthz_returns_ok_json() {
        use axum::body::Body;
        use axum::http::Request;
        use tower::ServiceExt;

        let app = build_router(test_state());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("healthz must respond");
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read body");
        let value: serde_json::Value =
            serde_json::from_slice(&body).expect("healthz body must be JSON");
        assert_eq!(value["status"], "ok");
    }
}
