//! REST endpoints for libraries & governance (Khetm Stage 2).
//!
//! Thin translation layer over
//! `open_drive_core::services::libraries`: extract the caller, build
//! [`RequestMeta`], call the service. All authorization (visibility,
//! membership, responsible scope, content rules) lives in the
//! service and the permission engine, never here.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::error::AppResult;
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::libraries::{
    AddContentRequest, AssignResponsibleRequest, CreateLibraryRequest, SectionRequest,
    UpdateLibraryRequest, add_content, assign_responsible, create_library, create_section,
    delete_library, delete_section, get_library, join_library, leave_library, list_content,
    list_libraries, list_members, list_responsibilities, list_sections, remove_content,
    remove_member, remove_responsible, update_library, update_section,
};

use super::auth::{CurrentUser, request_meta};
use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
        .route("/libraries", get(list_handler).post(create_handler))
        .route(
            "/libraries/{id}",
            get(get_handler)
                .patch(update_handler)
                .delete(delete_handler),
        )
        .route("/libraries/{id}/join", post(join_handler))
        .route("/libraries/{id}/leave", post(leave_handler))
        .route("/libraries/{id}/members", get(members_handler))
        .route(
            "/libraries/{id}/members/{user_id}",
            delete(remove_member_handler),
        )
        .route(
            "/libraries/{id}/sections",
            get(sections_handler).post(create_section_handler),
        )
        .route(
            "/libraries/{id}/sections/{section_id}",
            patch(update_section_handler).delete(delete_section_handler),
        )
        .route(
            "/libraries/{id}/responsibilities",
            get(responsibilities_handler).post(assign_responsible_handler),
        )
        .route(
            "/libraries/{id}/responsibilities/{responsibility_id}",
            delete(remove_responsible_handler),
        )
        .route(
            "/libraries/{id}/content",
            get(content_handler).post(add_content_handler),
        )
        .route(
            "/libraries/{id}/content/{reference_id}",
            delete(remove_content_handler),
        )
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    q: Option<String>,
    mine: Option<bool>,
    limit: Option<i64>,
}

async fn list_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<ListQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_libraries(
        &state.db,
        &user.as_actor(),
        query.q.as_deref(),
        query.mine.unwrap_or(false),
        query.limit.unwrap_or(100),
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

async fn create_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    Json(req): Json<CreateLibraryRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let library = create_library(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(library)?))
}

async fn get_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let library = get_library(&state.db, &user.as_actor(), &library_id).await?;
    Ok(Json(serde_json::to_value(library)?))
}

async fn update_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<UpdateLibraryRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let library =
        update_library(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(library)?))
}

async fn delete_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_library(&state.db, &user.as_actor(), &meta, &library_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let library = join_library(&state.db, &user.as_actor(), &meta, &library_id).await?;
    Ok(Json(serde_json::to_value(library)?))
}

async fn leave_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    leave_library(&state.db, &user.as_actor(), &meta, &library_id).await?;
    Ok(Json(json!({ "left": true })))
}

async fn members_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_members(&state.db, &user.as_actor(), &library_id).await?;
    Ok(Json(json!({ "items": items })))
}

async fn remove_member_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, user_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    remove_member(&state.db, &user.as_actor(), &meta, &library_id, &user_id).await?;
    Ok(Json(json!({ "removed": true })))
}

async fn sections_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_sections(&state.db, &user.as_actor(), &library_id).await?;
    Ok(Json(json!({ "items": items })))
}

async fn create_section_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<SectionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let section =
        create_section(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(section)?))
}

async fn update_section_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, section_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(req): Json<SectionRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let section = update_section(
        &state.db,
        &user.as_actor(),
        &meta,
        &library_id,
        &section_id,
        &req,
    )
    .await?;
    Ok(Json(serde_json::to_value(section)?))
}

async fn delete_section_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, section_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_section(&state.db, &user.as_actor(), &meta, &library_id, &section_id).await?;
    Ok(Json(json!({ "deleted": true })))
}

async fn responsibilities_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let items = list_responsibilities(&state.db, &user.as_actor(), &library_id).await?;
    Ok(Json(json!({ "items": items })))
}

async fn assign_responsible_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<AssignResponsibleRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let responsibility =
        assign_responsible(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(responsibility)?))
}

async fn remove_responsible_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, responsibility_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    remove_responsible(
        &state.db,
        &user.as_actor(),
        &meta,
        &library_id,
        &responsibility_id,
    )
    .await?;
    Ok(Json(json!({ "removed": true })))
}

#[derive(Debug, Deserialize)]
struct ContentQuery {
    /// Section id, or `none` for the unsectioned area; absent = all.
    section_id: Option<String>,
    limit: Option<i64>,
}

async fn content_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    Query(query): Query<ContentQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let section_filter = match query.section_id.as_deref() {
        None => None,
        Some("none") => Some(None),
        Some(id) => Some(Some(id)),
    };
    let items = list_content(
        &state.db,
        &user.as_actor(),
        &library_id,
        section_filter,
        query.limit.unwrap_or(200),
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

async fn add_content_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<AddContentRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let reference =
        add_content(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(reference)?))
}

async fn remove_content_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, reference_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    remove_content(
        &state.db,
        &user.as_actor(),
        &meta,
        &library_id,
        &reference_id,
    )
    .await?;
    Ok(Json(json!({ "removed": true })))
}
