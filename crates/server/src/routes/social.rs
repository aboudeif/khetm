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
    UpdateProfileRequest, follow, get_profile, list_followers_page, list_following_page, unfollow,
    update_my_profile,
};

use super::auth::{CurrentUser, read_actor, request_meta};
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
    user: Option<CurrentUser>,
    Path(user_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let profile = get_profile(&state.db, &actor, &user_id).await?;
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
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn following_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<FollowingQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_following_page(
        &state.db,
        &user.as_actor(),
        query.kind.as_deref(),
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

#[derive(Debug, Deserialize)]
struct FollowersQuery {
    limit: Option<i64>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn followers_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(user_id): Path<String>,
    Query(query): Query<FollowersQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let _actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_followers_page(
        &state.db,
        &user_id,
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}
