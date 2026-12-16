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
    CreateAppealRequest, CreateReportRequest, DecideAppealRequest, ModerationActionRequest,
    act_on_report, block_user, create_appeal, create_report, decide_appeal, list_appeals_page,
    list_blocks_page, list_moderation_actions_page, list_my_appeals_page, list_my_reports_page,
    list_reports_page, moderate_target, unblock_user,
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
        .route("/appeals", post(create_appeal_handler))
        .route("/appeals/mine", get(my_appeals_handler))
        .route("/moderation/appeals", get(appeals_queue_handler))
        .route(
            "/moderation/appeals/{id}/decision",
            post(decide_appeal_handler),
        )
        .route("/moderation/actions", get(moderation_actions_handler))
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
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn my_reports_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_my_reports_page(
        &state.db,
        &user.as_actor(),
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn queue_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_reports_page(
        &state.db,
        &user.as_actor(),
        query.status.as_deref(),
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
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

#[derive(Debug, Deserialize)]
struct BlocksQuery {
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn blocks_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<BlocksQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_blocks_page(
        &state.db,
        &user.as_actor(),
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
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

async fn create_appeal_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<CreateAppealRequest>,
) -> AppResult<Response> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    if let Some(retry_after) = check_social_write(&state, &user.id) {
        return Ok(rate_limited_response(retry_after));
    }
    let meta = request_meta(&headers);
    let appeal = create_appeal(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(appeal)?).into_response())
}

async fn my_appeals_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_my_appeals_page(
        &state.db,
        &user.as_actor(),
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn appeals_queue_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_appeals_page(
        &state.db,
        &user.as_actor(),
        query.status.as_deref(),
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn decide_appeal_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(appeal_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<DecideAppealRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let appeal = decide_appeal(&state.db, &user.as_actor(), &meta, &appeal_id, &req).await?;
    Ok(Json(serde_json::to_value(appeal)?))
}

#[derive(Debug, Deserialize)]
struct ActionsQuery {
    target_kind: Option<String>,
    target_id: Option<String>,
    moderator_id: Option<String>,
    action: Option<String>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn moderation_actions_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ActionsQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_moderation_actions_page(
        &state.db,
        &user.as_actor(),
        query.target_kind.as_deref(),
        query.target_id.as_deref(),
        query.moderator_id.as_deref(),
        query.action.as_deref(),
        query.page_token.as_deref(),
        query.page_size.unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}
