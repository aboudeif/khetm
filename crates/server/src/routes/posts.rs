//! REST endpoints for posts, post comments & reactions
//! (Khetm Stage 2). Thin layer over
//! `open_drive_core::services::posts`.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, patch, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::posts::{
    CreateCommentRequest, CreatePostRequest, SetReactionRequest, UpdateBodyRequest, create_comment,
    create_post, delete_comment, delete_post, get_post, list_attachable_files, list_comments_page,
    list_posts_page, remove_reaction, set_reaction, update_comment, update_post,
};

use super::auth::{CurrentUser, read_actor, request_meta};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/posts", get(list_handler).post(create_handler))
        .route("/attachable-files", get(attachable_handler))
        .route(
            "/posts/{id}",
            get(get_handler)
                .patch(update_handler)
                .delete(delete_handler),
        )
        .route(
            "/posts/{id}/comments",
            get(comments_handler).post(create_comment_handler),
        )
        .route(
            "/post-comments/{id}",
            patch(update_comment_handler).delete(delete_comment_handler),
        )
        .route(
            "/reactions/{target_kind}/{target_id}",
            put(set_reaction_handler).delete(remove_reaction_handler),
        )
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    author_id: Option<String>,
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
    let page = list_posts_page(
        &state.db,
        &actor,
        query.author_id.as_deref(),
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
    Json(req): Json<CreatePostRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    // Idempotency-Key replay protection (§2.21): a retried publish
    // returns the original post instead of creating a duplicate.
    let idempotency_key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    if let Some(key) = &idempotency_key {
        use open_drive_core::services::idempotency::{Claim, claim, complete, release};
        match claim(&state.db, &user.id, "POST /posts", key).await? {
            Claim::Replay(value) => return Ok(Json(value)),
            Claim::Claimed => {
                let result = create_post(&state.db, &user.as_actor(), &meta, &req).await;
                match result {
                    Ok(post) => {
                        let value = serde_json::to_value(post)?;
                        complete(&state.db, &user.id, "POST /posts", key, &value).await?;
                        return Ok(Json(value));
                    }
                    Err(err) => {
                        let _ = release(&state.db, &user.id, "POST /posts", key).await;
                        return Err(err);
                    }
                }
            }
        }
    }
    let post = create_post(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(post)?))
}

async fn get_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(post_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let post = get_post(&state.db, &actor, &post_id).await?;
    Ok(Json(serde_json::to_value(post)?))
}

async fn update_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(post_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateBodyRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let post = update_post(&state.db, &user.as_actor(), &meta, &post_id, &req).await?;
    Ok(Json(serde_json::to_value(post)?))
}

async fn delete_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(post_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_post(&state.db, &user.as_actor(), &meta, &post_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

#[derive(Debug, Deserialize)]
struct CommentsQuery {
    limit: Option<i64>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn comments_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(post_id): Path<String>,
    Query(query): Query<CommentsQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_comments_page(
        &state.db,
        &actor,
        &post_id,
        query.page_token.as_deref(),
        query.page_size.or(query.limit).unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}

async fn create_comment_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(post_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<CreateCommentRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let comment = create_comment(&state.db, &user.as_actor(), &meta, &post_id, &req).await?;
    Ok(Json(serde_json::to_value(comment)?))
}

async fn update_comment_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(comment_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateBodyRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let comment = update_comment(&state.db, &user.as_actor(), &meta, &comment_id, &req).await?;
    Ok(Json(serde_json::to_value(comment)?))
}

async fn delete_comment_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(comment_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_comment(&state.db, &user.as_actor(), &meta, &comment_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn set_reaction_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((target_kind, target_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(req): Json<SetReactionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let reactions = set_reaction(
        &state.db,
        &user.as_actor(),
        &meta,
        &target_kind,
        &target_id,
        &req,
    )
    .await?;
    Ok(Json(
        json!({ "reactions": reactions, "my_reaction": req.kind }),
    ))
}

async fn remove_reaction_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((target_kind, target_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let reactions =
        remove_reaction(&state.db, &user.as_actor(), &meta, &target_kind, &target_id).await?;
    Ok(Json(json!({ "reactions": reactions, "my_reaction": null })))
}

#[derive(Debug, Deserialize)]
struct AttachableQuery {
    q: Option<String>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

/// `GET /attachable-files` (B-11): own + Public attachable files.
async fn attachable_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<AttachableQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_attachable_files(
        &state.db,
        &user.as_actor(),
        query.q.as_deref(),
        query.page_token.as_deref(),
        query.page_size.unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}
