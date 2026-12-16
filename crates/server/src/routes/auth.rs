//! Authenticated-caller extraction for Stream 5 routes.
//!
//! Contract with Stream 2 (auth): Stream 2's auth middleware verifies
//! the session cookie / Bearer JWT / API key and inserts a
//! [`CurrentUser`] into request extensions. These routes only read that
//! extension — they never parse credentials themselves. If the extension
//! is absent the request is unauthenticated (`401`).
//!
//! Integration tests supply the extension directly from a test-only
//! middleware (see `crates/server/tests/common.rs`); production never
//! uses that path.

use axum::extract::FromRequestParts;
use axum::extract::OptionalFromRequestParts;
use axum::http::HeaderMap;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use open_drive_core::error::{AppError, AppResult};
use open_drive_core::services::auth_service::{AuthMethod, valid_scopes};
use open_drive_core::services::{Actor, RequestMeta};
use open_drive_core::types::Id;

/// The authenticated caller, as established by Stream 2's auth layer.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    /// The caller's user id.
    pub id: String,
    /// Whether the caller is an admin.
    pub is_admin: bool,
    /// How the caller authenticated (Phase 1, item 1.9): the CSRF
    /// middleware only challenges cookie (`Session`) callers — a
    /// Bearer JWT or API key is an explicit, non-ambient credential
    /// and is never CSRF-checked.
    pub method: AuthMethod,
    /// Scopes granted to this credential (integration round, batch
    /// B1): a session / API JWT carries every scope in the catalogue
    /// (it represents the user, so session behaviour is unchanged);
    /// an API key carries only its own scopes. Route handlers enforce
    /// these via [`CurrentUser::require_scope`] — before this field
    /// existed the scopes were dropped here and a read-only key could
    /// delete, share and upload.
    pub scopes: Vec<String>,
    /// The API key's optional root-folder restriction (`None` = whole
    /// drive; always `None` for session / API JWT). Enforced by the
    /// root-confinement middleware plus service checks (upload-token
    /// minting already enforced it in the service).
    pub root_folder_id: Option<String>,
}

impl CurrentUser {
    /// Convert into the service-layer [`Actor`].
    pub fn as_actor(&self) -> Actor {
        Actor::new(&self.id, self.is_admin).with_root_folder(self.root_folder_id.clone())
    }

    /// Whether this credential grants `scope`.
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|granted| granted == scope)
    }

    /// Require `scope`, else `403 forbidden` (the same error the
    /// account-surface guard returns for API keys; no detail about
    /// which scope was missing is leaked beyond the stable code).
    pub fn require_scope(&self, scope: &str) -> AppResult<()> {
        if self.has_scope(scope) {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }

    /// Require at least one of `scopes` (the tus / upload-token rule:
    /// `uploads:create` OR `files:write`), else `403 forbidden`.
    pub fn require_any_scope(&self, scopes: &[&str]) -> AppResult<()> {
        if scopes.iter().any(|scope| self.has_scope(scope)) {
            Ok(())
        } else {
            Err(AppError::Forbidden)
        }
    }

    /// Forbid API-key callers on the account surface (avatar,
    /// dashboard, lookup, backup status, …): an API key is a scoped
    /// integration credential, never an account credential. Session
    /// and API JWT callers pass — the same rule
    /// `auth_api::authenticate_account` applies to the handlers that
    /// resolve credentials from headers themselves.
    pub fn require_account_method(&self) -> AppResult<()> {
        match self.method {
            AuthMethod::Session | AuthMethod::ApiJwt => Ok(()),
            AuthMethod::ApiKey => Err(AppError::Forbidden),
        }
    }
}

impl<S> FromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<CurrentUser>()
            .cloned()
            .ok_or(AppError::Unauthorized)
    }
}

/// The optional form of [`CurrentUser`]: axum 0.8's `Option<T>`
/// extractor requires `T: OptionalFromRequestParts`, and a plain
/// `FromRequestParts` impl is not enough. A missing extension is
/// `Ok(None)` — never an error — so the tus routes can fall back to
/// the upload-JWT caller resolution; a present extension is `Some`.
/// This is the same read as `FromRequestParts` above, only optional.
impl<S> OptionalFromRequestParts<S> for CurrentUser
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        Ok(parts.extensions.get::<CurrentUser>().cloned())
    }
}

/// Build [`RequestMeta`] for an audit event from request headers:
/// source IP from `X-Forwarded-For` (first entry, as set by the reverse
/// proxy — FR-O2), user agent from `User-Agent`, correlation id from
/// `X-Request-Id` when the client supplies one, otherwise generated
/// server-side. No header value is ever trusted as an identity.
pub fn request_meta(headers: &HeaderMap) -> RequestMeta {
    let actor_ip = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let user_agent = headers
        .get("user-agent")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let correlation_id = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .filter(|value| !value.is_empty())
        .or_else(|| Some(Id::new().to_string()));
    RequestMeta::new(actor_ip, user_agent, correlation_id)
}

/// Test-only auth middleware: reads `x-test-user-id` (+ `x-test-admin:
/// true`) and inserts a [`CurrentUser`]. Used ONLY by the integration
/// tests in `crates/server/tests/`; it is never mounted in production
/// routing. (Kept here so the tests and the routes share the exact
/// extension type.)
///
/// The simulated auth method comes from `x-test-auth-method`
/// (`session` / `api_jwt` / `api_key`) and defaults to `api_jwt`: the
/// header simulates an explicit Bearer caller, never an ambient
/// cookie, so existing mutation tests (which model API clients) are
/// not CSRF-challenged. CSRF tests opt into `session` explicitly.
///
/// The simulated scopes come from `x-test-scopes` (comma-separated,
/// e.g. `files:read` for a read-only API key) and default to every
/// valid scope, so existing tests keep modelling a full-access
/// caller; scope-enforcement tests opt into a restricted set (an
/// empty header value means no scopes at all).
pub async fn test_auth_middleware(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if let Some(user_id) = request
        .headers()
        .get("x-test-user-id")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
    {
        let is_admin = request
            .headers()
            .get("x-test-admin")
            .and_then(|value| value.to_str().ok())
            == Some("true");
        let method = match request
            .headers()
            .get("x-test-auth-method")
            .and_then(|value| value.to_str().ok())
        {
            Some("session") => AuthMethod::Session,
            Some("api_key") => AuthMethod::ApiKey,
            _ => AuthMethod::ApiJwt,
        };
        let scopes = match request
            .headers()
            .get("x-test-scopes")
            .and_then(|value| value.to_str().ok())
        {
            Some(raw) => raw
                .split(',')
                .map(str::trim)
                .filter(|scope| !scope.is_empty())
                .map(str::to_string)
                .collect(),
            None => valid_scopes().cloned().unwrap_or_default(),
        };
        request.extensions_mut().insert(CurrentUser {
            id: user_id,
            is_admin,
            method,
            scopes,
            root_folder_id: None,
        });
    }
    next.run(request).await
}

/// Render an [`AppError`] as the standard error body (used by the
/// export handler, which returns a raw [`Response`]).
pub fn error_response(err: AppError) -> Response {
    let status = err.status_code();
    let body = serde_json::json!({
        "code": err.code(),
        "message": err.message_key(),
    });
    (status, axum::Json(body)).into_response()
}

/// First path segments a root-confined API key may reach: the
/// file/folder surface plus search, uploads and share management
/// for nodes inside the root. Everything else (social, libraries,
/// account, notifications, moderation, …) is denied — confinement
/// is in addition to scopes, never a grant.
const ROOT_CONFINED_SURFACES: &[&str] = &[
    "nodes", "files", "folders", "trash", "search", "uploads", "shares", "jobs", "activity",
];

/// Root-folder confinement middleware (API keys with
/// `root_folder_id`): denies non-file surfaces, checks node ids in
/// the path against the root subtree, and confines the node
/// listing to the root when no parent is given. Body-carried
/// targets (move destination, folder parent, share/grant target,
/// upload folder) are checked in the services via
/// `Actor::root_folder_id`.
pub async fn root_confinement_middleware(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let Some(user) = request.extensions().get::<CurrentUser>().cloned() else {
        return next.run(request).await;
    };
    let Some(root) = user.root_folder_id.clone() else {
        return next.run(request).await;
    };
    let path = request.uri().path().to_string();
    let rest = path.strip_prefix("/api/v1").unwrap_or(&path);
    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let Some(first) = segments.first() else {
        return next.run(request).await;
    };
    if !ROOT_CONFINED_SURFACES.contains(first) {
        return AppError::Forbidden.into_response();
    }
    // Node-id path check: /nodes/{id}/…, /files/{id}/…,
    // /trash/{id}/… (literal sub-actions excluded).
    if matches!(*first, "nodes" | "files" | "trash")
        && let Some(id) = segments.get(1)
        && !matches!(*id, "download-zip" | "restore" | "delete")
    {
        let kind = if *first == "files" { "file" } else { "folder" };
        let within = if *first == "files" {
            open_drive_core::services::node_within_root(&state.db, &root, "file", id).await
        } else {
            // Nodes/trash ids may be files or folders.
            match open_drive_core::services::node_within_root(&state.db, &root, "file", id).await {
                Ok(true) => Ok(true),
                _ => open_drive_core::services::node_within_root(&state.db, &root, kind, id).await,
            }
        };
        match within {
            Ok(true) => {}
            _ => return AppError::NotFound.into_response(),
        }
    }
    // Node listing without a parent lists the confinement root,
    // not the drive root; an explicit parent must be inside.
    if *first == "nodes" && segments.len() == 1 {
        let query = request.uri().query().unwrap_or("").to_string();
        let parent = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("parent_id="))
            .map(str::to_string);
        match parent {
            Some(parent_id) => {
                let within =
                    open_drive_core::services::folder_within_root(&state.db, &root, &parent_id)
                        .await;
                if !matches!(within, Ok(true)) {
                    return AppError::NotFound.into_response();
                }
            }
            None => {
                let new_query = if query.is_empty() {
                    format!("parent_id={root}")
                } else {
                    format!("{query}&parent_id={root}")
                };
                if let Ok(uri) = format!("{}?{}", request.uri().path(), new_query).parse() {
                    *request.uri_mut() = uri;
                }
            }
        }
    }
    next.run(request).await
}

/// Actor for a public read endpoint (§2.8): authenticated callers
/// keep scope enforcement; anonymous callers get the anonymous
/// actor, for whom services expose Public content only.
pub fn read_actor(user: &Option<CurrentUser>, scope: &str) -> AppResult<Actor> {
    match user {
        Some(user) => {
            user.require_scope(scope)?;
            Ok(user.as_actor())
        }
        None => Ok(Actor::anonymous()),
    }
}
