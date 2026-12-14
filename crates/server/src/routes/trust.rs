//! REST endpoints for reports, moderation, and user blocking
//! (Khetm Stage 4). Thin layer over
//! `open_drive_core::services::trust`. Report creation is rate
//! limited on the social-write budget (abuse prevention).
//! Moderation endpoints are admin-only (enforced in the service).

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::trust::{
    CreateReportRequest, ModerationActionRequest, act_on_report, block_user, create_report,
    list_blocks, list_my_reports, list_reports, moderate_target, unblock_user,
};

use super::auth::{CurrentUser, request_meta};
use crate::routes::rate_limit::{check_social_write, rate_limited_response};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/reports", post(create_report_handler))
        .route("/reports/mine", get(my_reports_handler))
        .route("/moderation/reports", get(queue_handler))
        .route("/moderation/reports/{id}/action", post(act_handler))
        .route(
            "/moderation/targets/{target_kind}/{target_id}/action",
            post(moderate_target_handler),
        )
        .route("/moderation/users/{id}/suspend", post(suspend_handler))
        .route("/moderation/users/{id}/unsuspend", post(unsuspend_handler))
        .route(
            "/users/{id}/block",
            post(block_handler).delete(unblock_handler),
        )
        .route("/me/blocks", get(blocks_handler))
}

async fn create_report_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<CreateReportRequest>,
) -> AppResult<Response> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    if let Some(retry_after) = check_social_write(&state, &user.id) {
        return Ok(rate_limited_response(retry_after));
    }
    let meta = request_meta(&headers);
    let report = create_report(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(report)?).into_response())
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
    limit: Option<i64>,
}

async fn my_reports_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_my_reports(&state.db, &user.as_actor(), query.limit.unwrap_or(50)).await?;
    Ok(Json(json!({ "items": items })))
}

async fn queue_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_reports(
        &state.db,
        &user.as_actor(),
        query.status.as_deref(),
        query.limit.unwrap_or(50),
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

async fn act_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(report_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<ModerationActionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let report = act_on_report(&state.db, &user.as_actor(), &meta, &report_id, &req).await?;
    Ok(Json(serde_json::to_value(report)?))
}

async fn moderate_target_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((target_kind, target_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(req): Json<ModerationActionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    moderate_target(
        &state.db,
        &user.as_actor(),
        &meta,
        &target_kind,
        &target_id,
        &req,
    )
    .await?;
    Ok(Json(json!({ "action": req.action })))
}

async fn block_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(user_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    block_user(&state.db, &user.as_actor(), &meta, &user_id).await?;
    Ok(Json(json!({ "blocked": true })))
}

async fn unblock_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(user_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    unblock_user(&state.db, &user.as_actor(), &meta, &user_id).await?;
    Ok(Json(json!({ "blocked": false })))
}

async fn blocks_handler(
    State(state): State<AppState>,
    user: CurrentUser,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_blocks(&state.db, &user.as_actor()).await?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
struct SuspendBody {
    #[serde(default)]
    note: String,
}

async fn suspend_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(user_id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<SuspendBody>>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let req = ModerationActionRequest {
        action: "suspend".to_string(),
        note: body.map(|Json(b)| b.note).unwrap_or_default(),
    };
    moderate_target(&state.db, &user.as_actor(), &meta, "user", &user_id, &req).await?;
    Ok(Json(json!({ "suspended": true })))
}

async fn unsuspend_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(user_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let req = ModerationActionRequest {
        action: "unsuspend".to_string(),
        note: String::new(),
    };
    moderate_target(&state.db, &user.as_actor(), &meta, "user", &user_id, &req).await?;
    Ok(Json(json!({ "suspended": false })))
}
