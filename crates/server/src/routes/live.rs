//! REST endpoints for live sessions (Khetm Stage 4). Thin layer
//! over `open_drive_core::services::live`. Creation is rate
//! limited on the social-write budget (abuse prevention).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::live::{
    CreateLiveMessageRequest, CreateLiveSessionRequest, UpdateLiveSessionRequest, create_message,
    create_session, delete_message, delete_session, get_session, join_session, leave_session,
    list_messages_page, list_sessions_page, transition_session, update_session,
};

use super::auth::{CurrentUser, read_actor, request_meta};
use crate::routes::rate_limit::{check_social_write, rate_limited_response};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/live-sessions", get(list_handler).post(create_handler))
        .route(
            "/live-sessions/{id}",
            get(get_handler)
                .patch(update_handler)
                .delete(delete_handler),
        )
        .route("/live-sessions/{id}/start", post(start_handler))
        .route("/live-sessions/{id}/end", post(end_handler))
        .route("/live-sessions/{id}/cancel", post(cancel_handler))
        .route("/live-sessions/{id}/join", post(join_handler))
        .route("/live-sessions/{id}/leave", post(leave_handler))
        .route(
            "/live-sessions/{id}/messages",
            get(messages_handler).post(create_message_handler),
        )
        .route(
            "/live-sessions/{id}/messages/{message_id}",
            axum::routing::delete(delete_message_handler),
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
    let page = list_sessions_page(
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
    Json(req): Json<CreateLiveSessionRequest>,
) -> AppResult<Response> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    if let Some(retry_after) = check_social_write(&state, &user.id) {
        return Ok(rate_limited_response(retry_after));
    }
    let meta = request_meta(&headers);
    let session = create_session(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(session)?).into_response())
}

async fn get_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(session_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let session = get_session(&state.db, &actor, &session_id).await?;
    Ok(Json(serde_json::to_value(session)?))
}

async fn update_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateLiveSessionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let session = update_session(&state.db, &user.as_actor(), &meta, &session_id, &req).await?;
    Ok(Json(serde_json::to_value(session)?))
}

async fn delete_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_session(&state.db, &user.as_actor(), &meta, &session_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn transition(
    state: &AppState,
    user: &CurrentUser,
    headers: &HeaderMap,
    session_id: &str,
    action: &str,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(headers);
    let session =
        transition_session(&state.db, &user.as_actor(), &meta, session_id, action).await?;
    Ok(Json(serde_json::to_value(session)?))
}

async fn start_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    transition(&state, &user, &headers, &session_id, "start").await
}

async fn end_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    transition(&state, &user, &headers, &session_id, "end").await
}

async fn cancel_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    transition(&state, &user, &headers, &session_id, "cancel").await
}

async fn join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let session = join_session(&state.db, &user.as_actor(), &meta, &session_id).await?;
    Ok(Json(serde_json::to_value(session)?))
}

async fn leave_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let session = leave_session(&state.db, &user.as_actor(), &meta, &session_id).await?;
    Ok(Json(serde_json::to_value(session)?))
}

#[derive(Debug, Deserialize)]
struct MessagesQuery {
    limit: Option<i64>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn messages_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(session_id): Path<String>,
    Query(query): Query<MessagesQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_messages_page(
        &state.db,
        &actor,
        &session_id,
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn create_message_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(session_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<CreateLiveMessageRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let message = create_message(&state.db, &user.as_actor(), &meta, &session_id, &req).await?;
    Ok(Json(serde_json::to_value(message)?))
}

async fn delete_message_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((session_id, message_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_message(&state.db, &user.as_actor(), &meta, &session_id, &message_id).await?;
    Ok(Json(json!({ "deleted": true })))
}
