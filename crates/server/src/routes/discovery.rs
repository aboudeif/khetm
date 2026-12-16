//! REST endpoints for unified search & discovery (Khetm Stage 3).
//!
//! Thin translation layer over
//! `open_drive_core::services::discovery`. The inherited
//! `GET /search` file search is unchanged; unified search lives at
//! `GET /search/unified`.

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::SCOPE_FILES_READ;
use open_drive_core::services::discovery::{
    SEARCH_PAGE_DEFAULT, UnifiedType, discovery, unified_search,
};

use super::auth::{CurrentUser, read_actor};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/search/unified", get(unified_search_handler))
        .route("/discovery", get(discovery_handler))
}

#[derive(Debug, Deserialize)]
struct UnifiedSearchQuery {
    q: String,
    #[serde(rename = "type")]
    ty: Option<String>,
    cursor: Option<String>,
    limit: Option<i64>,
}

async fn unified_search_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Query(query): Query<UnifiedSearchQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let ty = UnifiedType::parse(query.ty.as_deref().unwrap_or("all"))?;
    let page = unified_search(
        &state.db,
        &actor,
        &query.q,
        ty,
        query.cursor.as_deref(),
        query.limit.unwrap_or(SEARCH_PAGE_DEFAULT),
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
}

#[derive(Debug, Deserialize)]
struct DiscoveryQuery {
    limit: Option<i64>,
}

async fn discovery_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Query(query): Query<DiscoveryQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let found = discovery(&state.db, &actor, query.limit.unwrap_or(5)).await?;
    Ok(Json(serde_json::to_value(found)?))
}
