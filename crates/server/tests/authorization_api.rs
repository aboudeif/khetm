//! HTTP route-level authorization tests (Khetm gap closure, gap 8):
//! the critical paths exercised through the REAL production router,
//! not just the service layer —
//!
//! - a private file is invisible via the API (metadata + download);
//! - Read without the Download capability cannot download bytes;
//! - blocked content is invisible to the blocker;
//! - a suspended user's content/profile hide from others (the login
//!   rejection itself is covered in core auth tests; the test auth
//!   middleware here bypasses credential checks by design);
//! - the membership approval flow end to end over HTTP, including
//!   the members-only + open-policy join fix.
//!
//! Authentication is supplied by the test-only middleware
//! (`x-test-user-id` / `x-test-admin`), exactly like `api_v1`.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::http::{Method, StatusCode};
use common::{call, seed_fixture};
use open_drive::app::build_router;
use open_drive::routes::auth::test_auth_middleware;
use open_drive::state::AppState;
use open_drive_core::config::Config;
use open_drive_core::db::Db;
use open_drive_core::storage::LocalBlobStore;
use serde_json::json;

const OWNER: Option<(&str, bool)> = Some(("user-owner", false));
const OTHER: Option<(&str, bool)> = Some(("user-other", false));
const ADMIN: Option<(&str, bool)> = Some(("user-admin", true));

struct AuthzApp {
    app: Router,
    db: Db,
    #[allow(dead_code)]
    dir: PathBuf,
}

static TEST_DIR_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn test_app() -> AuthzApp {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "khetm-authz-test-{}-{nanos}-{}",
        std::process::id(),
        TEST_DIR_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let db_path = dir.join("test.db");
    let mut vars = HashMap::new();
    vars.insert(
        "OPEN_DRIVE_DATABASE_URL".to_string(),
        format!("sqlite://{}", db_path.display()),
    );
    vars.insert(
        "OPEN_DRIVE_SECRET_KEY".to_string(),
        "test-only-secret-key".to_string(),
    );
    let config = Config::from_map(&vars).expect("test config must load");
    let db = Db::connect(&config).await.expect("migrations must apply");
    seed_fixture(&db).await;
    let state = AppState::new(
        Arc::new(config),
        db.clone(),
        LocalBlobStore::new(dir.join("blobs")),
    );
    let app = build_router(state).layer(axum::middleware::from_fn(test_auth_middleware));
    AuthzApp { app, db, dir }
}

async fn set_sharing_mode(db: &Db, file_id: &str, mode: &str) {
    sqlx::query("UPDATE files SET sharing_mode = ? WHERE id = ?")
        .bind(mode)
        .bind(file_id)
        .execute(db.pool())
        .await
        .expect("set sharing mode");
}

#[tokio::test]
async fn private_file_is_invisible_via_api() {
    let ctx = test_app().await;
    // file-1 is private by default.
    let (status, _) = call(&ctx.app, Method::GET, "/api/v1/nodes/file-1", OTHER, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "private metadata hidden");
    let (status, _) = call(
        &ctx.app,
        Method::GET,
        "/api/v1/files/file-1/download",
        OTHER,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "private download hidden");
    // The owner still sees it.
    let (status, _) = call(&ctx.app, Method::GET, "/api/v1/nodes/file-1", OWNER, None).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn read_without_download_capability_cannot_download() {
    let ctx = test_app().await;
    // Public grants Read, not Download (documented default #5).
    set_sharing_mode(&ctx.db, "file-1", "public").await;
    let (status, _) = call(&ctx.app, Method::GET, "/api/v1/nodes/file-1", OTHER, None).await;
    assert_eq!(status, StatusCode::OK, "public file readable");
    let (status, body) = call(
        &ctx.app,
        Method::GET,
        "/api/v1/files/file-1/download",
        OTHER,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "download denied: {body}");
}

#[tokio::test]
async fn blocked_content_is_invisible() {
    let ctx = test_app().await;
    set_sharing_mode(&ctx.db, "file-1", "public").await;
    let (status, _) = call(
        &ctx.app,
        Method::POST,
        "/api/v1/users/user-owner/block",
        OTHER,
        None,
    )
    .await;
    assert!(status.is_success(), "block: {status}");
    let (status, _) = call(&ctx.app, Method::GET, "/api/v1/nodes/file-1", OTHER, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "blocked owner file hidden");
    let (status, _) = call(
        &ctx.app,
        Method::GET,
        "/api/v1/users/user-owner/profile",
        OTHER,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "blocked profile hidden");
}

#[tokio::test]
async fn suspended_user_content_and_profile_hide_and_restore() {
    let ctx = test_app().await;
    set_sharing_mode(&ctx.db, "file-1", "public").await;
    // Non-admin cannot suspend.
    let (status, _) = call(
        &ctx.app,
        Method::POST,
        "/api/v1/moderation/users/user-owner/suspend",
        OTHER,
        Some(json!({ "note": "spam" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Admin suspends; content + profile hide from others, preserved.
    let (status, _) = call(
        &ctx.app,
        Method::POST,
        "/api/v1/moderation/users/user-owner/suspend",
        ADMIN,
        Some(json!({ "note": "spam" })),
    )
    .await;
    assert!(status.is_success(), "suspend: {status}");
    let (status, _) = call(&ctx.app, Method::GET, "/api/v1/nodes/file-1", OTHER, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "suspended file hidden");
    let (status, _) = call(
        &ctx.app,
        Method::GET,
        "/api/v1/users/user-owner/profile",
        OTHER,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "suspended profile hidden");
    // Unsuspend restores visibility (nothing was deleted).
    let (status, _) = call(
        &ctx.app,
        Method::POST,
        "/api/v1/moderation/users/user-owner/unsuspend",
        ADMIN,
        None,
    )
    .await;
    assert!(status.is_success(), "unsuspend: {status}");
    let (status, _) = call(&ctx.app, Method::GET, "/api/v1/nodes/file-1", OTHER, None).await;
    assert_eq!(status, StatusCode::OK, "restored after unsuspend");
}

#[tokio::test]
async fn membership_approval_flow_over_http() {
    let ctx = test_app().await;
    // Owner creates an approval-policy public library.
    let (status, body) = call(
        &ctx.app,
        Method::POST,
        "/api/v1/libraries",
        OWNER,
        Some(json!({
            "name": "Approval Lib",
            "visibility": "public",
            "membership_policy": "approval",
        })),
    )
    .await;
    assert!(status.is_success(), "create: {status} {body}");
    let library_id = body["data"]["id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .expect("library id")
        .to_string();
    // Direct join is refused; a request is required.
    let (status, body) = call(
        &ctx.app,
        Method::POST,
        &format!("/api/v1/libraries/{library_id}/join"),
        OTHER,
        None,
    )
    .await;
    // Policy refusals use the validation envelope (422 + code).
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "join needs approval"
    );
    assert_eq!(
        body["error"]["details"]["detail"], "library.membership_requires_approval",
        "{body}"
    );
    let (status, body) = call(
        &ctx.app,
        Method::POST,
        &format!("/api/v1/libraries/{library_id}/join-requests"),
        OTHER,
        None,
    )
    .await;
    assert!(status.is_success(), "request: {status} {body}");
    let request_id = body["data"]["id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .expect("request id")
        .to_string();
    // Owner sees and approves it; the requester becomes a member.
    let (status, body) = call(
        &ctx.app,
        Method::GET,
        &format!("/api/v1/libraries/{library_id}/join-requests"),
        OWNER,
        None,
    )
    .await;
    assert!(status.is_success(), "list: {status}");
    let listed = body["data"].as_array();
    assert_eq!(listed.map(|rows| rows.len()), Some(1));
    let (status, _) = call(
        &ctx.app,
        Method::POST,
        &format!("/api/v1/libraries/{library_id}/join-requests/{request_id}/approve"),
        OWNER,
        None,
    )
    .await;
    assert!(status.is_success(), "approve: {status}");
    let (status, body) = call(
        &ctx.app,
        Method::GET,
        &format!("/api/v1/libraries/{library_id}"),
        OTHER,
        None,
    )
    .await;
    assert!(status.is_success(), "get library: {status}");
    let is_member = body["data"]["is_member"]
        .as_bool()
        .or_else(|| body["is_member"].as_bool());
    assert_eq!(is_member, Some(true), "member after approval: {body}");
}

#[tokio::test]
async fn members_only_open_library_not_joinable_by_id() {
    let ctx = test_app().await;
    let (status, body) = call(
        &ctx.app,
        Method::POST,
        "/api/v1/libraries",
        OWNER,
        Some(json!({
            "name": "Hidden Lib",
            "visibility": "members",
            "membership_policy": "open",
        })),
    )
    .await;
    assert!(status.is_success(), "create: {status} {body}");
    let library_id = body["data"]["id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .expect("library id")
        .to_string();
    // Knowing the id is not enough: invisible = NotFound (gap 2 fix).
    let (status, _) = call(
        &ctx.app,
        Method::POST,
        &format!("/api/v1/libraries/{library_id}/join"),
        OTHER,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &ctx.app,
        Method::GET,
        &format!("/api/v1/libraries/{library_id}"),
        OTHER,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
