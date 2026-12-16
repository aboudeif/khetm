//! REST endpoints for contributions and distribution-rights
//! declarations (Khetm Stage 4). Thin layer over
//! `open_drive_core::services::contributions`. Creation is rate
//! limited on the social-write budget (abuse prevention).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::contributions::{
    CreateContributionRequest, SetRightsDeclarationRequest, UpdateContributionRequest,
    create_contribution, delete_contribution, get_contribution, get_rights_declaration,
    list_contributions_page, set_rights_declaration, update_contribution,
};

use super::auth::{CurrentUser, read_actor, request_meta};
use crate::routes::rate_limit::{check_social_write, rate_limited_response};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/contributions", get(list_handler).post(create_handler))
        .route(
            "/contributions/{id}",
            get(get_handler)
                .patch(update_handler)
                .delete(delete_handler),
        )
        .route(
            "/nodes/{node_kind}/{node_id}/rights",
            get(get_rights_handler).put(set_rights_handler),
        )
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    node_kind: Option<String>,
    node_id: Option<String>,
    author_id: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn list_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_contributions_page(
        &state.db,
        &actor,
        query.node_kind.as_deref(),
        query.node_id.as_deref(),
        query.author_id.as_deref(),
        query.kind.as_deref(),
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn create_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<CreateContributionRequest>,
) -> AppResult<Response> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    if let Some(retry_after) = check_social_write(&state, &user.id) {
        return Ok(rate_limited_response(retry_after));
    }
    let meta = request_meta(&headers);
    let contribution = create_contribution(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(contribution)?).into_response())
}

async fn get_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(contribution_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let contribution = get_contribution(&state.db, &actor, &contribution_id).await?;
    Ok(Json(serde_json::to_value(contribution)?))
}

async fn update_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(contribution_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateContributionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let contribution =
        update_contribution(&state.db, &user.as_actor(), &meta, &contribution_id, &req).await?;
    Ok(Json(serde_json::to_value(contribution)?))
}

async fn delete_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(contribution_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_contribution(&state.db, &user.as_actor(), &meta, &contribution_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn get_rights_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path((node_kind, node_id)): Path<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let declaration = get_rights_declaration(&state.db, &actor, &node_kind, &node_id).await?;
    Ok(Json(json!({ "declaration": declaration })))
}

async fn set_rights_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((node_kind, node_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(req): Json<SetRightsDeclarationRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let declaration = set_rights_declaration(
        &state.db,
        &user.as_actor(),
        &meta,
        &node_kind,
        &node_id,
        &req,
    )
    .await?;
    Ok(Json(serde_json::to_value(declaration)?))
}
