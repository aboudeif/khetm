//! REST endpoints for debates (Khetm Stage 4). Thin layer over
//! `open_drive_core::services::debates`. Creation is rate limited
//! on the social-write budget (abuse prevention). Reactions on
//! debates/arguments use the shared `/reactions/{kind}/{id}`
//! endpoints.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::debates::{
    CreateArgumentRequest, CreateDebateRequest, JoinDebateRequest, UpdateDebateRequest,
    create_argument, create_debate, delete_argument, delete_debate, get_debate, join_debate,
    leave_debate, list_arguments_page, list_debates_page, set_debate_status, update_debate,
};

use super::auth::{CurrentUser, read_actor, request_meta};
use crate::routes::rate_limit::{check_social_write, rate_limited_response};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/debates", get(list_handler).post(create_handler))
        .route(
            "/debates/{id}",
            get(get_handler)
                .patch(update_handler)
                .delete(delete_handler),
        )
        .route("/debates/{id}/close", post(close_handler))
        .route("/debates/{id}/reopen", post(reopen_handler))
        .route("/debates/{id}/join", post(join_handler))
        .route("/debates/{id}/leave", post(leave_handler))
        .route(
            "/debates/{id}/arguments",
            get(arguments_handler).post(create_argument_handler),
        )
        .route(
            "/debates/{id}/arguments/{argument_id}",
            axum::routing::delete(delete_argument_handler),
        )
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
    node_kind: Option<String>,
    node_id: Option<String>,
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
    let page = list_debates_page(
        &state.db,
        &actor,
        query.status.as_deref(),
        query.node_kind.as_deref(),
        query.node_id.as_deref(),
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
    Json(req): Json<CreateDebateRequest>,
) -> AppResult<Response> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    if let Some(retry_after) = check_social_write(&state, &user.id) {
        return Ok(rate_limited_response(retry_after));
    }
    let meta = request_meta(&headers);
    let debate = create_debate(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(debate)?).into_response())
}

async fn get_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(debate_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let debate = get_debate(&state.db, &actor, &debate_id).await?;
    Ok(Json(serde_json::to_value(debate)?))
}

async fn update_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateDebateRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let debate = update_debate(&state.db, &user.as_actor(), &meta, &debate_id, &req).await?;
    Ok(Json(serde_json::to_value(debate)?))
}

async fn delete_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_debate(&state.db, &user.as_actor(), &meta, &debate_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn close_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let debate =
        set_debate_status(&state.db, &user.as_actor(), &meta, &debate_id, "closed").await?;
    Ok(Json(serde_json::to_value(debate)?))
}

async fn reopen_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let debate = set_debate_status(&state.db, &user.as_actor(), &meta, &debate_id, "open").await?;
    Ok(Json(serde_json::to_value(debate)?))
}

async fn join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<JoinDebateRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let debate = join_debate(&state.db, &user.as_actor(), &meta, &debate_id, &req).await?;
    Ok(Json(serde_json::to_value(debate)?))
}

async fn leave_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let debate = leave_debate(&state.db, &user.as_actor(), &meta, &debate_id).await?;
    Ok(Json(serde_json::to_value(debate)?))
}

#[derive(Debug, Deserialize)]
struct ArgumentsQuery {
    limit: Option<i64>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn arguments_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(debate_id): Path<String>,
    Query(query): Query<ArgumentsQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_arguments_page(
        &state.db,
        &actor,
        &debate_id,
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn create_argument_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(debate_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<CreateArgumentRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let argument = create_argument(&state.db, &user.as_actor(), &meta, &debate_id, &req).await?;
    Ok(Json(serde_json::to_value(argument)?))
}

async fn delete_argument_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((debate_id, argument_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_argument(&state.db, &user.as_actor(), &meta, &debate_id, &argument_id).await?;
    Ok(Json(json!({ "deleted": true })))
}
