//! Account + dashboard endpoints (review-fix round, item 10).
//!
//! - `PUT /api/v1/account/avatar` — upload an avatar (multipart
//!   `avatar` field, images only, max 5 MiB); returns
//!   `{"avatar_url": "/api/v1/account/avatar"}`.
//! - `GET /api/v1/account/avatar` — serve the caller's avatar bytes
//!   (404 when none is set).
//! - `GET /api/v1/users/{id}/avatar` — serve one user's avatar bytes
//!   (404 when the user has none set, or the user does not exist).
//!   This is the URL the comment views return as `author_avatar_url`
//!   (audit 4c): the account route serves the caller only, so it
//!   cannot label another user's comments.
//! - `DELETE /api/v1/account/avatar` — clear the avatar.
//! - `GET /api/v1/dashboard/stats` — live storage/counts/activity/
//!   recent-uploads aggregates (all real, never fabricated).
//! - `GET /api/v1/users/lookup?email=<email>` — find a user by exact
//!   email (case-insensitive) for share grants; returns only
//!   id/email/name, 404 `user.not_found` when no match, rate-limited
//!   on the search budget (120/minute per user).
//!
//! Thin translation layer: no business rule lives in a handler —
//! validation, storage and aggregates all live in
//! `open-drive-core`'s auth and dashboard services. The name-edit
//! (`PATCH /api/v1/me`) and password-change
//! (`POST /api/v1/auth/change-password`) endpoints already exist in
//! `routes::auth_api` and are not duplicated here.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::config::{MULTIPART_FORM_OVERHEAD_BYTES, SECS_PER_HOUR};
use open_drive_core::error::{AppError, AppResult};
use open_drive_core::services::auth_service::AuthService;
use open_drive_core::services::dashboard::dashboard_stats;

use crate::routes::rate_limit::{check_search, rate_limited_response};
use crate::state::AppState;

use super::auth::{CurrentUser, request_meta};

/// Build the account/dashboard router. Paths are relative; the router
/// is merged into the `/api/v1` nest by `app::build_router`. The avatar
/// PUT carries its own body limit (the configured avatar cap plus the
/// multipart overhead): axum's default 2 MiB limit would reject a
/// 5 MiB avatar before the handler's streaming cap ever saw it.
pub fn routes(state: AppState) -> Router<AppState> {
    let avatar_limit = usize::try_from(state.config.avatar_max_bytes)
        .unwrap_or(usize::MAX)
        .saturating_add(MULTIPART_FORM_OVERHEAD_BYTES);
    Router::new()
        .route(
            "/account/avatar",
            put(put_avatar_handler).layer(DefaultBodyLimit::max(avatar_limit)),
        )
        .route(
            "/account/avatar",
            get(get_avatar_handler).delete(delete_avatar_handler),
        )
        .route("/users/{id}/avatar", get(user_avatar_handler))
        .route("/dashboard/stats", get(dashboard_stats_handler))
        .route("/me/export", get(export_account_handler))
        .route("/me", delete(delete_account_handler))
        .route("/users/lookup", get(lookup_user_handler))
}

/// The auth service for a handler, built from shared state (the same
/// construction as `routes::auth_api`).
fn service(state: &AppState) -> AuthService {
    AuthService::new(
        state.db.clone(),
        state.config.clone(),
        state.auth_rate_limiter.clone(),
    )
}

/// `PUT /api/v1/account/avatar` — store the caller's avatar. The
/// `avatar` multipart field is streamed with the configured cap
/// enforced while reading (a field past the cap is a 413 before its
/// bytes land in RAM); the service re-checks size and image type.
async fn put_avatar_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    mut multipart: Multipart,
) -> AppResult<Json<serde_json::Value>> {
    user.require_account_method()?;
    let mut avatar: Option<Vec<u8>> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::validation_failed("account.avatar_invalid_upload"))?
    {
        if field.name() != Some("avatar") {
            // Unknown fields are drained, not buffered: a stray large
            // field must not land in RAM.
            while let Some(_chunk) = field
                .chunk()
                .await
                .map_err(|_| AppError::validation_failed("account.avatar_invalid_upload"))?
            {
            }
            continue;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|_| AppError::validation_failed("account.avatar_invalid_upload"))?
        {
            bytes.extend_from_slice(&chunk);
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > state.config.avatar_max_bytes {
                return Err(AppError::PayloadTooLarge);
            }
        }
        avatar = Some(bytes);
    }
    let Some(bytes) = avatar else {
        return Err(AppError::validation_failed("account.avatar_missing"));
    };
    let url = service(&state)
        .set_avatar(&state.blobs, &user.id, &bytes)
        .await?;
    Ok(Json(json!({ "avatar_url": url })))
}

/// `GET /api/v1/account/avatar` — serve the caller's avatar bytes
/// with the sniffed content type (404 when none is set). A
/// non-JSON body passes through the `/api/v1` envelope untouched.
async fn get_avatar_handler(
    State(state): State<AppState>,
    user: CurrentUser,
) -> AppResult<Response> {
    user.require_account_method()?;
    let Some((bytes, mime)) = service(&state).avatar_bytes(&state.blobs, &user.id).await? else {
        return Err(AppError::NotFound);
    };
    Ok(avatar_response(bytes, &mime))
}

/// `GET /api/v1/users/{id}/avatar` — serve one user's avatar bytes
/// (audit 4c: this is the URL the comment views return as
/// `author_avatar_url`). 404 when the user has no avatar set, or the
/// user does not exist. Authenticated like every other `/api/v1`
/// route; the bytes are the user's public profile picture, the same
/// image the Dashboard shows. A non-JSON body passes through the
/// `/api/v1` envelope untouched.
async fn user_avatar_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(user_id): Path<String>,
) -> AppResult<Response> {
    // Public profile avatar (§2.8): anonymous-readable. API keys
    // stay off the account surface.
    if let Some(user) = &user {
        user.require_account_method()?;
    }
    let Some((bytes, mime)) = service(&state).avatar_bytes(&state.blobs, &user_id).await? else {
        return Err(AppError::NotFound);
    };
    Ok(avatar_response(bytes, &mime))
}

/// Avatar-bytes response shared by the account and per-user avatar
/// routes: the sniffed content type, private to the viewer,
/// revalidated hourly at most.
fn avatar_response(bytes: Vec<u8>, mime: &str) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(mime)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    // Private to this user, revalidated hourly at most.
    if let Ok(max_age) = HeaderValue::from_str(&format!("private, max-age={SECS_PER_HOUR}")) {
        headers.insert(header::CACHE_CONTROL, max_age);
    }
    (StatusCode::OK, headers, Body::from(bytes)).into_response()
}

/// `DELETE /api/v1/account/avatar` — clear the caller's avatar.
/// Clearing an unset avatar is a no-op success.
async fn delete_avatar_handler(
    State(state): State<AppState>,
    user: CurrentUser,
) -> AppResult<Json<serde_json::Value>> {
    user.require_account_method()?;
    service(&state).delete_avatar(&user.id).await?;
    Ok(Json(json!({ "avatar_url": null })))
}

/// `GET /api/v1/dashboard/stats` — live dashboard aggregates for the
/// caller (storage, counts, 7-day activity, recent uploads).
async fn dashboard_stats_handler(
    State(state): State<AppState>,
    user: CurrentUser,
) -> AppResult<Json<serde_json::Value>> {
    user.require_account_method()?;
    let stats = dashboard_stats(&state.db, &state.config, &user.id).await?;
    Ok(Json(serde_json::to_value(stats)?))
}

/// Query string for `GET /api/v1/users/lookup`.
#[derive(Debug, Deserialize)]
struct LookupQuery {
    email: String,
}

/// `GET /api/v1/users/lookup?email=<email>` — find a user by exact
/// email (case-insensitive) for share grants. Returns only
/// id/email/name; 404 `user.not_found` when no match. Rate-limited
/// on the search budget (120/minute per user).
async fn lookup_user_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<LookupQuery>,
) -> AppResult<Response> {
    user.require_account_method()?;
    if let Some(retry_after) = check_search(&state, &user.id) {
        return Ok(rate_limited_response(retry_after));
    }
    let found = service(&state).lookup_user_by_email(&query.email).await?;
    Ok(Json(json!({
        "id": found.id,
        "email": found.email,
        "name": found.name,
    }))
    .into_response())
}

/// `GET /api/v1/me/export` — the caller's data export as a JSON
/// attachment (§2.22). Session/API-JWT only, never an API key:
/// a leaked scoped key must not exfiltrate the whole account.
async fn export_account_handler(
    State(state): State<AppState>,
    user: CurrentUser,
) -> AppResult<Response> {
    user.require_account_method()?;
    let export =
        open_drive_core::services::account::export_account(&state.db, &user.as_actor()).await?;
    let body = serde_json::to_string_pretty(&export)?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"khetm-account-export.json\""),
    );
    Ok((StatusCode::OK, headers, Body::from(body)).into_response())
}

#[derive(Debug, Deserialize)]
struct DeleteAccountBody {
    password: String,
}

/// `DELETE /api/v1/me` — password-confirmed account deletion
/// (anonymization, §2.22; see docs/privacy.md for retention).
/// Session/API-JWT only, never an API key.
async fn delete_account_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<DeleteAccountBody>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_account_method()?;
    let meta = request_meta(&headers);
    open_drive_core::services::account::delete_account(
        &state.db,
        &user.as_actor(),
        &meta,
        &req.password,
    )
    .await?;
    Ok(Json(json!({ "deleted": true })))
}
