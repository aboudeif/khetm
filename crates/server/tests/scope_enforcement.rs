//! Integration tests for API-key scope enforcement (integration
//! round, batch B1).
//!
//! Before this batch the auth middleware dropped the credential's
//! scopes when building `CurrentUser`, so a `files:read`-only key
//! could delete, share and upload. These tests drive the REAL
//! production router two ways:
//!
//! - simulated restricted keys via the test-only middleware
//!   (`x-test-auth-method: api_key` + `x-test-scopes: …`), which
//!   exercises the handler-level `require_scope` gates route by
//!   route;
//! - a real registered user + real API keys (`X-API-Key`), which
//!   proves the production `auth_middleware` plumbs scopes through
//!   and that session auth is unaffected.

mod common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use common::{call_raw, seed_fixture};
use open_drive::app::build_router;
use open_drive::routes::auth::test_auth_middleware;
use open_drive::state::AppState;
use open_drive_core::config::Config;
use open_drive_core::db::Db;
use open_drive_core::storage::LocalBlobStore;
use serde_json::{Value, json};
use tower::ServiceExt;

const OWNER: Option<(&str, bool)> = Some(("user-owner", false));

struct ScopeApp {
    app: Router,
    db: Db,
    #[allow(dead_code)]
    dir: PathBuf,
}

static TEST_DIR_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn test_app() -> ScopeApp {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "open-drive-scope-test-{}-{nanos}-{}",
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
    let state = AppState::new(
        Arc::new(config),
        db.clone(),
        LocalBlobStore::new(dir.join("blobs")),
    );
    let app = build_router(state).layer(axum::middleware::from_fn(test_auth_middleware));
    ScopeApp { app, db, dir }
}

/// Headers simulating an API key carrying exactly `scopes`.
fn key_headers(scopes: &str) -> [(&str, &str); 2] {
    [("x-test-auth-method", "api_key"), ("x-test-scopes", scopes)]
}

/// One JSON call as the simulated key; returns status + parsed body.
async fn call_key(
    app: &Router,
    method: Method,
    uri: &str,
    scopes: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _headers, bytes) =
        call_raw(app, method, uri, OWNER, body, &key_headers(scopes)).await;
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("response body must be JSON")
    };
    (status, value)
}

/// Assert a scope rejection: 403 with the stable `forbidden` code.
fn assert_forbidden(status: StatusCode, body: &Value) {
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["error"]["code"], "forbidden", "{body}");
}

/// One multipart `POST /api/v1/files` as the simulated key.
async fn upload_multipart(app: &Router, scopes: &str) -> StatusCode {
    let boundary = "scope-test-boundary";
    let mut body: Vec<u8> = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"hello.txt\"\r\n",
    );
    body.extend_from_slice(b"Content-Type: text/plain\r\n\r\nhello\r\n");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let request = Request::builder()
        .method(Method::POST)
        .uri("/api/v1/files")
        .header("x-test-user-id", "user-owner")
        .header("x-test-auth-method", "api_key")
        .header("x-test-scopes", scopes)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(Body::from(body))
        .expect("upload request");
    app.clone()
        .oneshot(request)
        .await
        .expect("app must respond")
        .status()
}

/// One tus creation (`POST /api/v1/uploads`) as the simulated key.
async fn tus_create(app: &Router, scopes: &str) -> StatusCode {
    let (status, _headers, _bytes) = call_raw(
        app,
        Method::POST,
        "/api/v1/uploads",
        OWNER,
        None,
        &[
            ("x-test-auth-method", "api_key"),
            ("x-test-scopes", scopes),
            ("tus-resumable", "1.0.0"),
            ("upload-length", "5"),
            // `filename <base64("hello.txt")>`; creation needs a name.
            ("upload-metadata", "filename aGVsbG8udHh0"),
        ],
    )
    .await;
    status
}

#[tokio::test]
async fn read_only_key_reads_but_cannot_mutate_share_or_upload() {
    let app = test_app().await;
    seed_fixture(&app.db).await;
    let read = "files:read";

    // Reads pass.
    for uri in [
        "/api/v1/nodes",
        "/api/v1/nodes/file-1",
        "/api/v1/nodes/file-1/path",
        "/api/v1/search?q=report",
        "/api/v1/trash",
        "/api/v1/shares",
        "/api/v1/files/file-1/shares",
        "/api/v1/shared-with-me",
        "/api/v1/favorites",
        "/api/v1/playlists",
        "/api/v1/classifications",
        "/api/v1/files/file-1/comments",
        "/api/v1/activity",
        "/api/v1/jobs",
        "/api/v1/notifications",
    ] {
        let (status, body) = call_key(&app.app, Method::GET, uri, read, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri}: {body}");
    }

    // Mutations are 403 `forbidden`, whatever the route group.
    for (method, uri, body) in [
        (
            Method::POST,
            "/api/v1/folders",
            Some(json!({ "kind": "folder", "name": "Nope" })),
        ),
        (
            Method::PATCH,
            "/api/v1/nodes/file-1",
            Some(json!({ "name": "renamed.pdf", "base_version": 1 })),
        ),
        (Method::DELETE, "/api/v1/nodes/file-1", None),
        (
            Method::POST,
            "/api/v1/nodes/file-1/move",
            Some(json!({ "parent_id": null, "base_version": 1 })),
        ),
        (Method::POST, "/api/v1/trash/file-1/restore", None),
        (Method::DELETE, "/api/v1/trash/file-1", None),
        (Method::PUT, "/api/v1/files/file-1/favorite", None),
        (
            Method::POST,
            "/api/v1/playlists",
            Some(json!({ "name": "Nope" })),
        ),
        (
            Method::POST,
            "/api/v1/files/file-1/comments",
            Some(json!({ "body": "hi" })),
        ),
        (Method::POST, "/api/v1/notifications/read-all", None),
        (
            Method::POST,
            "/api/v1/shares",
            Some(json!({ "file_id": "file-1", "role": "viewer" })),
        ),
    ] {
        let (status, body) = call_key(&app.app, method.clone(), uri, read, body).await;
        assert_forbidden(status, &body);
    }

    // Upload surfaces are closed to a read-only key.
    assert_eq!(
        upload_multipart(&app.app, read).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(tus_create(&app.app, read).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn write_key_mutates_but_cannot_share_and_share_key_cannot_read() {
    let app = test_app().await;
    seed_fixture(&app.db).await;
    let write = "files:read,files:write";

    // Folder creation + multipart upload + delete pass with write.
    let (status, body) = call_key(
        &app.app,
        Method::POST,
        "/api/v1/folders",
        write,
        Some(json!({ "kind": "folder", "name": "Projects" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let projects_id = body["data"]["id"].as_str().expect("folder id").to_string();
    assert_eq!(upload_multipart(&app.app, write).await, StatusCode::CREATED);
    let (status, body) = call_key(
        &app.app,
        Method::DELETE,
        &format!("/api/v1/nodes/{projects_id}"),
        write,
        None,
    )
    .await;
    assert!(
        status.is_success(),
        "write key delete must pass the scope gate: {status} {body}"
    );

    // …but sharing needs its own scope.
    let (status, body) = call_key(
        &app.app,
        Method::POST,
        "/api/v1/shares",
        write,
        Some(json!({ "file_id": "file-1", "role": "viewer" })),
    )
    .await;
    assert_forbidden(status, &body);

    // A shares:create-only key can create + revoke a share, but
    // cannot read the drive.
    let share = "shares:create";
    let (status, body) = call_key(&app.app, Method::GET, "/api/v1/nodes", share, None).await;
    assert_forbidden(status, &body);
    let (status, created) = call_key(
        &app.app,
        Method::POST,
        "/api/v1/shares",
        share,
        Some(json!({ "file_id": "file-1", "role": "viewer" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let share_id = created["data"]["id"]
        .as_str()
        .expect("created share id")
        .to_string();
    // Revoking needs shares:create too: a read key is refused, the
    // share key succeeds.
    let (status, body) = call_key(
        &app.app,
        Method::DELETE,
        &format!("/api/v1/shares/{share_id}"),
        "files:read",
        None,
    )
    .await;
    assert_forbidden(status, &body);
    let (status, body) = call_key(
        &app.app,
        Method::DELETE,
        &format!("/api/v1/shares/{share_id}"),
        share,
        None,
    )
    .await;
    assert!(
        status.is_success(),
        "revoke with shares:create: {status} {body}"
    );
}

#[tokio::test]
async fn uploads_scope_gates_tus_but_multipart_needs_write() {
    let app = test_app().await;
    seed_fixture(&app.db).await;

    // tus: uploads:create OR files:write (the minting rule).
    assert_eq!(
        tus_create(&app.app, "uploads:create").await,
        StatusCode::CREATED
    );
    assert_eq!(
        tus_create(&app.app, "files:write").await,
        StatusCode::CREATED
    );
    assert_eq!(
        tus_create(&app.app, "shares:create").await,
        StatusCode::FORBIDDEN
    );

    // Multipart small upload is a files:write mutation; an
    // uploads:create-only key does not pass it.
    assert_eq!(
        upload_multipart(&app.app, "uploads:create").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn api_key_is_forbidden_on_the_account_surface() {
    let app = test_app().await;
    seed_fixture(&app.db).await;
    // Even a key carrying every scope may not touch account routes.
    let all = "files:read,files:write,shares:create,uploads:create";
    for (method, uri) in [
        (Method::GET, "/api/v1/account/avatar"),
        (Method::DELETE, "/api/v1/account/avatar"),
        (Method::GET, "/api/v1/users/user-owner/avatar"),
        (Method::GET, "/api/v1/dashboard/stats"),
        (Method::GET, "/api/v1/users/lookup?email=owner@example.com"),
        (Method::GET, "/api/v1/system/backup-status"),
    ] {
        let (status, body) = call_key(&app.app, method.clone(), uri, all, None).await;
        assert_forbidden(status, &body);
    }

    // The same routes answer a session caller (default test scopes =
    // every scope, as a real session carries): dashboard + backup
    // status succeed, a missing avatar is an honest 404.
    for (uri, expected) in [
        ("/api/v1/dashboard/stats", StatusCode::OK),
        ("/api/v1/system/backup-status", StatusCode::OK),
        ("/api/v1/account/avatar", StatusCode::NOT_FOUND),
    ] {
        let (status, _headers, bytes) = call_raw(
            &app.app,
            Method::GET,
            uri,
            OWNER,
            None,
            &[("x-test-auth-method", "session")],
        )
        .await;
        assert_eq!(
            status,
            expected,
            "session GET {uri}: {}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

/// Register a user through the real flow; returns
/// `(access_token, cookie_header, csrf_token)`.
async fn register(app: &Router, email: &str) -> (String, String, String) {
    let (status, headers, bytes) = call_raw(
        app,
        Method::POST,
        "/api/v1/auth/register",
        None,
        Some(json!({
            "email": email,
            "password": "correct-horse-battery-staple",
            "display_name": "Scope Tester",
        })),
        &[],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let body: Value = serde_json::from_slice(&bytes).expect("register body");
    let access_token = body["data"]["access_token"]
        .as_str()
        .expect("access token")
        .to_string();
    let (cookie, csrf) = cookie_and_csrf(&headers);
    (access_token, cookie, csrf)
}

fn cookie_and_csrf(headers: &HeaderMap) -> (String, String) {
    let mut pairs = Vec::new();
    let mut csrf = String::new();
    for value in headers.get_all("set-cookie") {
        let value = value.to_str().expect("Set-Cookie ASCII");
        let pair = value.split(';').next().expect("cookie pair");
        if let Some(token) = pair.strip_prefix("open_drive_csrf=") {
            csrf = token.to_string();
        }
        pairs.push(pair.to_string());
    }
    assert!(!csrf.is_empty(), "register must set a CSRF cookie");
    (pairs.join("; "), csrf)
}

/// Create a real API key with `scopes` via the Bearer API JWT;
/// returns the raw key (shown once, never logged).
async fn create_real_key(app: &Router, access_token: &str, scopes: &[&str]) -> String {
    let auth = format!("Bearer {access_token}");
    let (status, _headers, bytes) = call_raw(
        app,
        Method::POST,
        "/api/v1/api-keys",
        None,
        Some(json!({ "name": "scope-test", "scopes": scopes })),
        &[("authorization", &auth)],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let body: Value = serde_json::from_slice(&bytes).expect("create key body");
    body["data"]["api_key"]["key"]
        .as_str()
        .expect("raw key in creation response")
        .to_string()
}

/// One JSON call with a real `X-API-Key`.
async fn call_real_key(
    app: &Router,
    method: Method,
    uri: &str,
    raw_key: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _headers, bytes) =
        call_raw(app, method, uri, None, body, &[("x-api-key", raw_key)]).await;
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("response body must be JSON")
    };
    (status, value)
}

#[tokio::test]
async fn real_read_only_api_key_is_scoped_end_to_end() {
    let app = test_app().await;
    let (access_token, cookie, csrf) = register(&app.app, "scoped@example.com").await;

    // Session auth is unaffected: a cookie mutation with its CSRF
    // token still creates a folder (sessions carry every scope).
    let (status, _headers, bytes) = call_raw(
        &app.app,
        Method::POST,
        "/api/v1/folders",
        None,
        Some(json!({ "kind": "folder", "name": "Session Folder" })),
        &[("cookie", &cookie), ("x-csrf-token", &csrf)],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let created: Value = serde_json::from_slice(&bytes).expect("folder body");
    let folder_id = created["data"]["id"]
        .as_str()
        .expect("folder id")
        .to_string();

    // A real read-only key: identity + reads + usage pass…
    let read_key = create_real_key(&app.app, &access_token, &["files:read"]).await;
    for uri in ["/api/v1/me", "/api/v1/nodes", "/api/v1/storage/usage"] {
        let (status, body) = call_real_key(&app.app, Method::GET, uri, &read_key, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri}: {body}");
    }
    // …mutations, sharing, minting and the account surface do not.
    for (method, uri, body) in [
        (Method::DELETE, format!("/api/v1/nodes/{folder_id}"), None),
        (
            Method::POST,
            "/api/v1/shares".to_string(),
            Some(json!({ "folder_id": folder_id, "role": "viewer" })),
        ),
        (
            Method::POST,
            "/api/v1/tokens/upload".to_string(),
            Some(json!({ "folder_id": folder_id })),
        ),
        (Method::GET, "/api/v1/settings".to_string(), None),
        (
            Method::GET,
            "/api/v1/settings/compression".to_string(),
            None,
        ),
        (Method::GET, "/api/v1/dashboard/stats".to_string(), None),
        (
            Method::PATCH,
            "/api/v1/me".to_string(),
            Some(json!({ "display_name": "Nope" })),
        ),
    ] {
        let (status, body) = call_real_key(&app.app, method, &uri, &read_key, body).await;
        assert_forbidden(status, &body);
    }

    // An uploads:create key still mints an upload token (the
    // sdk.spec.ts flow must keep working).
    let upload_key = create_real_key(&app.app, &access_token, &["uploads:create"]).await;
    let (status, body) = call_real_key(
        &app.app,
        Method::POST,
        "/api/v1/tokens/upload",
        &upload_key,
        Some(json!({ "folder_id": folder_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["data"]["token"].is_string(), "{body}");
}

/// Root-folder confinement (Wave 1 gap, Wave 3 tests): a key
/// confined to one folder can list/read inside it, cannot reach
/// nodes outside it (404, no existence oracle), and cannot use
/// non-file surfaces at all (403) — even with write scopes.
#[tokio::test]
async fn root_confined_key_cannot_escape_its_folder() {
    let app = test_app().await;
    let (access_token, cookie, csrf) = register(&app.app, "confined@example.com").await;
    let auth = format!("Bearer {access_token}");

    // Two sibling folders; the key is confined to the first.
    let mut folder_ids = Vec::new();
    for name in ["Confined Root", "Outside"] {
        let (status, _headers, bytes) = call_raw(
            &app.app,
            Method::POST,
            "/api/v1/folders",
            None,
            Some(json!({ "kind": "folder", "name": name })),
            &[("cookie", &cookie), ("x-csrf-token", &csrf)],
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        let created: Value = serde_json::from_slice(&bytes).expect("folder body");
        folder_ids.push(
            created["data"]["id"]
                .as_str()
                .expect("folder id")
                .to_string(),
        );
    }
    let (root_id, outside_id) = (&folder_ids[0], &folder_ids[1]);

    let (status, _headers, bytes) = call_raw(
        &app.app,
        Method::POST,
        "/api/v1/api-keys",
        None,
        Some(json!({
            "name": "confined",
            "scopes": ["files:read", "files:write"],
            "root_folder_id": root_id,
        })),
        &[("authorization", &auth)],
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let body: Value = serde_json::from_slice(&bytes).expect("create key body");
    let raw_key = body["data"]["api_key"]["key"]
        .as_str()
        .expect("raw key")
        .to_string();

    // Inside the root: listing (rewritten to the root) and the root
    // node itself are reachable.
    for uri in [
        "/api/v1/nodes".to_string(),
        format!("/api/v1/nodes?parent_id={root_id}"),
        format!("/api/v1/nodes/{root_id}"),
    ] {
        let (status, body) = call_real_key(&app.app, Method::GET, &uri, &raw_key, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri}: {body}");
    }

    // Outside the root: 404 (no existence oracle), for reads,
    // listings under the outside parent, and mutations.
    for (method, uri) in [
        (Method::GET, format!("/api/v1/nodes/{outside_id}")),
        (Method::GET, format!("/api/v1/nodes?parent_id={outside_id}")),
        (Method::DELETE, format!("/api/v1/nodes/{outside_id}")),
        (Method::GET, format!("/api/v1/files/{outside_id}/content")),
    ] {
        let (status, body) = call_real_key(&app.app, method.clone(), &uri, &raw_key, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {body}");
    }

    // Non-file surfaces are denied outright, even read-only ones
    // an unconfined read key could use.
    for uri in [
        "/api/v1/me",
        "/api/v1/libraries",
        "/api/v1/notifications",
        "/api/v1/feed/discover",
    ] {
        let (status, body) = call_real_key(&app.app, Method::GET, uri, &raw_key, None).await;
        assert_forbidden(status, &body);
    }

    // The outside folder still exists for the owner (the confined
    // DELETE above did not execute).
    let (status, _headers, _bytes) = call_raw(
        &app.app,
        Method::GET,
        &format!("/api/v1/nodes/{outside_id}"),
        None,
        None,
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}
