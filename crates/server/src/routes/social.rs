//! REST endpoints for profiles & follows (Khetm Stage 2).
//!
//! Thin translation layer over `open_drive_core::services::social`.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::social::{
    UpdateProfileRequest, follow, get_profile, list_followers, list_following, unfollow,
    update_my_profile,
};

use super::auth::{CurrentUser, request_meta};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/users/{id}/profile", get(profile_handler))
        .route("/users/{id}/followers", get(followers_handler))
        .route("/me/profile", patch(update_profile_handler))
        .route("/me/following", get(following_handler))
        .route(
            "/follows/{kind}/{id}",
            put(follow_handler).delete(unfollow_handler),
        )
}

async fn profile_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(user_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let profile = get_profile(&state.db, &user.as_actor(), &user_id).await?;
    Ok(Json(serde_json::to_value(profile)?))
}

async fn update_profile_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<UpdateProfileRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let profile = update_my_profile(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(profile)?))
}

async fn follow_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((kind, target_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    follow(&state.db, &user.as_actor(), &meta, &kind, &target_id).await?;
    Ok(Json(json!({
        "target_kind": kind,
        "target_id": target_id,
        "is_following": true,
    })))
}

async fn unfollow_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((kind, target_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    unfollow(&state.db, &user.as_actor(), &meta, &kind, &target_id).await?;
    Ok(Json(json!({
        "target_kind": kind,
        "target_id": target_id,
        "is_following": false,
    })))
}

#[derive(Debug, Deserialize)]
struct FollowingQuery {
    kind: Option<String>,
    limit: Option<i64>,
}

async fn following_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<FollowingQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_following(
        &state.db,
        &user.as_actor(),
        query.kind.as_deref(),
        query.limit.unwrap_or(200),
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
struct FollowersQuery {
    limit: Option<i64>,
}

async fn followers_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(user_id): Path<String>,
    Query(query): Query<FollowersQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_followers(&state.db, &user_id, query.limit.unwrap_or(200)).await?;
    Ok(Json(json!({ "items": items })))
}
