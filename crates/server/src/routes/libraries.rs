//! REST endpoints for libraries & governance (Khetm Stage 2).
//!
//! Thin translation layer over
//! `open_drive_core::services::libraries`: extract the caller, build
//! [`RequestMeta`], call the service. All authorization (visibility,
//! membership, responsible scope, content rules) lives in the
//! service and the permission engine, never here.

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use open_drive_core::config::{MULTIPART_FORM_OVERHEAD_BYTES, SECS_PER_HOUR};
use open_drive_core::error::{AppError, AppResult};
use open_drive_core::services::auth_service::{SCOPE_FILES_READ, SCOPE_FILES_WRITE};
use open_drive_core::services::libraries::{
    AddContentRequest, AssignResponsibleRequest, CreateLibraryRequest, InviteMemberRequest,
    JoinRequestBody, SectionRequest, TransferOwnershipRequest, UpdateLibraryRequest,
    UpdateSectionRequest, add_content, assign_responsible, cancel_join_request, cover_bytes,
    create_library, create_section, decide_join_request, delete_cover, delete_library,
    delete_section, get_library, invite_member, join_library, leave_library, list_content_page,
    list_invitations_page, list_join_requests_page, list_libraries_page, list_members_page,
    list_responsibilities_page, list_sections_page, my_invitations_page, my_join_requests_page,
    node_libraries, remove_content, remove_member, remove_responsible, request_join,
    respond_invitation, revoke_invitation, set_cover, transfer_ownership, update_library,
    update_section,
};

use super::auth::{CurrentUser, read_actor, request_meta};
use crate::state::AppState;

pub fn routes(state: AppState) -> Router<AppState> {
    let cover_limit = usize::try_from(state.config.avatar_max_bytes)
        .unwrap_or(usize::MAX)
        .saturating_add(MULTIPART_FORM_OVERHEAD_BYTES);
    Router::new()
        .route("/libraries", get(list_handler).post(create_handler))
        .route("/nodes/{kind}/{id}/libraries", get(node_libraries_handler))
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
        .route(
            "/libraries/{id}/join-requests",
            get(join_requests_handler).post(request_join_handler),
        )
        .route(
            "/libraries/{id}/join-requests/{request_id}/approve",
            post(approve_join_handler),
        )
        .route(
            "/libraries/{id}/join-requests/{request_id}/reject",
            post(reject_join_handler),
        )
        .route(
            "/libraries/{id}/join-requests/mine",
            delete(cancel_join_handler),
        )
        .route(
            "/libraries/{id}/invitations",
            get(invitations_handler).post(invite_handler),
        )
        .route(
            "/libraries/{id}/invitations/{invitation_id}",
            delete(revoke_invitation_handler),
        )
        .route("/me/library-invitations", get(my_invitations_handler))
        .route(
            "/me/library-invitations/{invitation_id}/accept",
            post(accept_invitation_handler),
        )
        .route(
            "/me/library-invitations/{invitation_id}/decline",
            post(decline_invitation_handler),
        )
        .route("/me/library-join-requests", get(my_join_requests_handler))
        .route(
            "/libraries/{id}/transfer-ownership",
            post(transfer_ownership_handler),
        )
        .route(
            "/libraries/{id}/cover",
            put(put_cover_handler).layer(DefaultBodyLimit::max(cover_limit)),
        )
        .route(
            "/libraries/{id}/cover",
            get(get_cover_handler).delete(delete_cover_handler),
        )
}

/// Cursor pagination query shared by the Wave 3 paginated lists
/// (§2.18): `?page_size=&page_token=`.
#[derive(Debug, Deserialize)]
struct PageQuery {
    page_size: Option<i64>,
    page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    q: Option<String>,
    mine: Option<bool>,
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
    let page = list_libraries_page(
        &state.db,
        &actor,
        query.q.as_deref(),
        query.mine.unwrap_or(false),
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
    Json(req): Json<CreateLibraryRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let library = create_library(&state.db, &user.as_actor(), &meta, &req).await?;
    Ok(Json(serde_json::to_value(library)?))
}

async fn get_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(library_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let library = get_library(&state.db, &actor, &library_id).await?;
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
    let library = update_library(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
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

#[derive(Debug, Deserialize)]
struct MembersQuery {
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn members_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(library_id): Path<String>,
    Query(query): Query<MembersQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_members_page(
        &state.db,
        &actor,
        &library_id,
        query.page_token.as_deref(),
        query.page_size.unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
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
    user: Option<CurrentUser>,
    Path(library_id): Path<String>,
    Query(query): Query<PageQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = list_sections_page(
        &state.db,
        &actor,
        &library_id,
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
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
    let section = create_section(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(section)?))
}

async fn update_section_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, section_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(req): Json<UpdateSectionRequest>,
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
    Query(query): Query<PageQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_responsibilities_page(
        &state.db,
        &user.as_actor(),
        &library_id,
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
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
    /// Legacy page-size alias; `page_size` wins when both are sent.
    limit: Option<i64>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn content_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(library_id): Path<String>,
    Query(query): Query<ContentQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let section_filter = match query.section_id.as_deref() {
        None => None,
        Some("none") => Some(None),
        Some(id) => Some(Some(id)),
    };
    let page = list_content_page(
        &state.db,
        &actor,
        &library_id,
        section_filter,
        query.page_token.as_deref(),
        query.page_size.or(query.limit),
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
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
    let reference = add_content(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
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

#[derive(Debug, Deserialize)]
struct StatusQuery {
    status: Option<String>,
    page_size: Option<i64>,
    page_token: Option<String>,
}

async fn request_join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    body: Option<Json<JoinRequestBody>>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let req = body.map(|Json(req)| req).unwrap_or_default();
    let request = request_join(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(request)?))
}

async fn join_requests_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    Query(query): Query<StatusQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_join_requests_page(
        &state.db,
        &user.as_actor(),
        &library_id,
        query.status.as_deref(),
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
}

async fn approve_join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, request_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let request = decide_join_request(
        &state.db,
        &user.as_actor(),
        &meta,
        &library_id,
        &request_id,
        true,
    )
    .await?;
    Ok(Json(serde_json::to_value(request)?))
}

async fn reject_join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, request_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let request = decide_join_request(
        &state.db,
        &user.as_actor(),
        &meta,
        &library_id,
        &request_id,
        false,
    )
    .await?;
    Ok(Json(serde_json::to_value(request)?))
}

async fn cancel_join_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    cancel_join_request(&state.db, &user.as_actor(), &meta, &library_id).await?;
    Ok(Json(json!({ "cancelled": true })))
}

async fn invite_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<InviteMemberRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let invitation = invite_member(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(invitation)?))
}

async fn invitations_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    Query(query): Query<StatusQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = list_invitations_page(
        &state.db,
        &user.as_actor(),
        &library_id,
        query.status.as_deref(),
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
}

async fn revoke_invitation_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path((library_id, invitation_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    revoke_invitation(
        &state.db,
        &user.as_actor(),
        &meta,
        &library_id,
        &invitation_id,
    )
    .await?;
    Ok(Json(json!({ "revoked": true })))
}

async fn my_invitations_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<PageQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = my_invitations_page(
        &state.db,
        &user.as_actor(),
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
}

async fn accept_invitation_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(invitation_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let invitation =
        respond_invitation(&state.db, &user.as_actor(), &meta, &invitation_id, true).await?;
    Ok(Json(serde_json::to_value(invitation)?))
}

async fn decline_invitation_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(invitation_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let invitation =
        respond_invitation(&state.db, &user.as_actor(), &meta, &invitation_id, false).await?;
    Ok(Json(serde_json::to_value(invitation)?))
}

async fn my_join_requests_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Query(query): Query<PageQuery>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_READ)?;
    let page = my_join_requests_page(
        &state.db,
        &user.as_actor(),
        query.page_token.as_deref(),
        query.page_size,
    )
    .await?;
    Ok(Json(serde_json::to_value(page)?))
}

async fn transfer_ownership_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<TransferOwnershipRequest>,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    let library = transfer_ownership(&state.db, &user.as_actor(), &meta, &library_id, &req).await?;
    Ok(Json(serde_json::to_value(library)?))
}

/// `PUT /libraries/{id}/cover` — multipart `cover` field, images
/// only, same cap as avatars (enforced while streaming).
async fn put_cover_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let mut cover: Option<Vec<u8>> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::validation_failed("library.cover_invalid_upload"))?
    {
        if field.name() != Some("cover") {
            while let Some(_chunk) = field
                .chunk()
                .await
                .map_err(|_| AppError::validation_failed("library.cover_invalid_upload"))?
            {
            }
            continue;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|_| AppError::validation_failed("library.cover_invalid_upload"))?
        {
            bytes.extend_from_slice(&chunk);
            if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > state.config.avatar_max_bytes {
                return Err(AppError::PayloadTooLarge);
            }
        }
        cover = Some(bytes);
    }
    let Some(bytes) = cover else {
        return Err(AppError::validation_failed("library.cover_missing"));
    };
    let meta = request_meta(&headers);
    let library = set_cover(
        &state.db,
        &state.blobs,
        &user.as_actor(),
        &meta,
        &library_id,
        &bytes,
        state.config.avatar_max_bytes,
    )
    .await?;
    Ok(Json(serde_json::to_value(library)?))
}

async fn get_cover_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path(library_id): Path<String>,
) -> AppResult<Response> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let Some((bytes, mime)) = cover_bytes(&state.db, &state.blobs, &actor, &library_id).await?
    else {
        return Err(AppError::NotFound);
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&mime)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    if let Ok(max_age) = HeaderValue::from_str(&format!("private, max-age={SECS_PER_HOUR}")) {
        headers.insert(header::CACHE_CONTROL, max_age);
    }
    Ok((StatusCode::OK, headers, Body::from(bytes)).into_response())
}

async fn delete_cover_handler(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(library_id): Path<String>,
    headers: HeaderMap,
) -> AppResult<Json<serde_json::Value>> {
    user.require_scope(SCOPE_FILES_WRITE)?;
    let meta = request_meta(&headers);
    delete_cover(&state.db, &user.as_actor(), &meta, &library_id).await?;
    Ok(Json(json!({ "cover_url": null })))
}

#[derive(Debug, Deserialize)]
struct NodeLibrariesQuery {
    page_size: Option<i64>,
    page_token: Option<String>,
}

/// `GET /nodes/{kind}/{id}/libraries` (B-06), authorization-aware.
async fn node_libraries_handler(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    Path((kind, node_id)): Path<(String, String)>,
    Query(query): Query<NodeLibrariesQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let actor = read_actor(&user, SCOPE_FILES_READ)?;
    let page = node_libraries(
        &state.db,
        &actor,
        &kind,
        &node_id,
        query.page_token.as_deref(),
        query.page_size.unwrap_or(50),
    )
    .await?;
    Ok(Json(
        json!({ "items": page.items, "next_page_token": page.next_page_token }),
    ))
}
