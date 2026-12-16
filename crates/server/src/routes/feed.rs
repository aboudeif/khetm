//! REST endpoints for feed walls (Khetm Stage 3).
//!
//! Thin translation layer over `open_drive_core::services::feed`.
//! Walls are presentations over the one social activity stream:
//! Discover, Following, personal, and library walls, each with
//! category tabs and opaque cursor pagination.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::SCOPE_FILES_READ;
use open_drive_core::services::feed::{FEED_PAGE_DEFAULT, FeedCategory, Wall, wall_feed};

use super::auth::{CurrentUser, read_actor};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/feed/discover", get(discover_handler))
        .route("/feed/following", get(following_handler))
        .route("/users/{id}/wall", get(personal_wall_handler))
        .route("/libraries/{id}/wall", get(library_wall_handler))
}

#[derive(Debug, Deserialize)]
struct FeedQuery {
    category: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

async fn wall_response(
    state: &AppState,
    user: &Option<CurrentUser>,
    wall: Wall,
    query: FeedQuery,
) -> AppResult<Json<serde_json::Value>> {
    // Discover/personal/library walls are public reads (§2.8);
    // the Following wall requires authentication (handler checks).
    let actor = read_actor(user, SCOPE_FILES_READ)?;
    let category = FeedCategory::parse(query.category.as_deref().unwrap_or("all"))?;
    let page = wall_feed(
        &state.db,
        &actor,
        &wall,
        category,
        query.cursor.as_deref(),
        query.limit.unwrap_or(FEED_PAGE_DEFAULT),
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
}

async fn discover_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Query(query): Query<FeedQuery>,
) -> AppResult<Json<serde_json::Value>> {
    wall_response(&state, &user, Wall::Discover, query).await
}

async fn following_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<FeedQuery>,
) -> AppResult<Json<serde_json::Value>> {
    wall_response(&state, &Some(user), Wall::Following, query).await
}

async fn personal_wall_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(user_id): Path<String>,
    Query(query): Query<FeedQuery>,
) -> AppResult<Json<serde_json::Value>> {
    wall_response(&state, &user, Wall::Personal(user_id), query).await
}

async fn library_wall_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(library_id): Path<String>,
    Query(query): Query<FeedQuery>,
) -> AppResult<Json<serde_json::Value>> {
    wall_response(&state, &user, Wall::Library(library_id), query).await
}
