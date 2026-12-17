//! Dynamic per-key CORS and security headers (doc 02 FR-E7, NFR-S7).
//!
//! `tower-http`'s `CorsLayer` is static: one allow-list for the whole
//! server. Khetm's allow-list is bound to each API key's registered
//! origins (`api_keys.origins`, FR-E7), so CORS is enforced here, per
//! request, against the credential the request carries:
//!
//! * **Actual (non-preflight) requests** — the credential is present, so
//!   the check is exact: `X-API-Key` looks the key up by its SHA-256
//!   hash (the same `sha256_hex` Stream 2 stores in `api_keys.key_hash`);
//!   a Bearer upload JWT contributes the `api_key_id` claim Stream 2's
//!   mint endpoint puts in it. The request's `Origin` is reflected only
//!   when it is in that credential's allow-list; any other origin gets
//!   no CORS headers and the browser blocks the page from reading the
//!   response. CORS is never authentication: a request without CORS
//!   headers is still processed, and Stream 2's auth still decides
//!   whether it succeeds.
//! * **Preflight (`OPTIONS`) requests** carry no credentials (browsers
//!   never send `Authorization` on a preflight), so no single key can be
//!   identified. The preflight is answered from the *union* of all
//!   non-revoked keys' origins. That leaks nothing secret (origins are
//!   public host names, not keys) and grants no data access — the actual
//!   request that follows is still checked exactly, per credential.
//! * Requests with no `Origin` header are not CORS requests and pass
//!   through untouched (same-origin browser calls, curl, server-to-server).
//! * A database error while resolving origins fails closed for CORS
//!   (no headers) and is logged; the request itself still runs.
//!
//! The JWT claim read here is deliberately *unverified*: CORS reflection
//! is not a security boundary — a forged JWT can only cause reflection
//! of an origin that is already allow-listed for the key it names, and
//! the forged token still fails Stream 2's verified auth downstream.
//! Never use this path for authentication.
//!
//! [`security_headers`] sets the app-wide default
//! `Content-Security-Policy: frame-ancestors 'self'` (clickjacking
//! protection for the first-party app). Preview embeds (`/s/{token}/
//! preview`, Stream 5) are exempt: a share preview is a read-only
//! bearer-token embed that is *meant* to be framed by whoever holds the
//! link, so that route sets its own `frame-ancestors` value (see the
//! `search-app-rs.md` snippet) instead of inheriting `'self'`.

use std::collections::HashSet;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use base64::Engine;

use open_drive_core::config::{
    HSTS_MAX_AGE_SECS, HTTP_REQUEST_TIMEOUT_SECS, SECS_PER_DAY, STATIC_ASSET_CACHE_MAX_AGE_SECS,
};
use open_drive_core::db::Db;
use open_drive_core::hash::sha256_hex;

use crate::state::AppState;

/// Methods the preflight response allows (the API's method set).
const CORS_ALLOW_METHODS: &str = "GET, POST, PATCH, HEAD, DELETE, OPTIONS";

/// Request headers the preflight response allows: auth, tus, the
/// CSRF token header (Phase 1, item 1.9), and the idempotency header.
const CORS_ALLOW_HEADERS: &str = "Authorization, Content-Type, X-API-Key, X-CSRF-Token, Upload-Length, Upload-Offset, Upload-Metadata, Tus-Resumable, Idempotency-Key";

/// Path prefix of the share-preview embed, which sets its own CSP
/// `frame-ancestors` value (see the module docs) instead of the app default.
const PREVIEW_PATH_PREFIX: &str = "/s/";

/// Dynamic per-key CORS middleware (see the module docs).
///
/// Wired in `app.rs` with
/// `middleware::from_fn_with_state(state.clone(), dynamic_cors)`.
pub async fn dynamic_cors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
    else {
        return next.run(request).await;
    };
    if request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
    {
        if let Some(response) = preflight(&state.db, &origin).await {
            return response;
        }
        // Origin not allow-listed (or the lookup failed): fall through
        // to the router without CORS headers, so the browser blocks the
        // actual request. The preflight itself is not an error.
        return next.run(request).await;
    }
    let allowed = match allowed_origins_for_request(&state.db, request.headers()).await {
        Ok(allowed) => allowed,
        Err(err) => {
            tracing::error!(error = %err, "cors origin lookup failed");
            HashSet::new()
        }
    };
    let mut response = next.run(request).await;
    if allowed.contains(&origin) {
        set_allow_origin(&mut response, &origin);
    }
    response
}

/// Answer a preflight from the union of all non-revoked keys' origins.
/// Returns `Some` with a `204` and the allow-list headers when the
/// origin is allow-listed; `None` when it is not (or the lookup failed),
/// so the caller falls through to the router without CORS headers and
/// the browser blocks the actual request.
async fn preflight(db: &Db, origin: &str) -> Option<Response> {
    let union = match all_key_origins(db).await {
        Ok(union) => union,
        Err(err) => {
            tracing::error!(error = %err, "cors preflight lookup failed");
            HashSet::new()
        }
    };
    if !union.contains(origin) {
        return None;
    }
    let mut response = Response::builder()
        .status(StatusCode::NO_CONTENT)
        .body(axum::body::Body::empty())
        .expect("empty response must build");
    set_allow_origin(&mut response, origin);
    if let Ok(methods) = HeaderValue::from_str(CORS_ALLOW_METHODS) {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_METHODS, methods);
    }
    if let Ok(headers) = HeaderValue::from_str(CORS_ALLOW_HEADERS) {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_HEADERS, headers);
    }
    // Preflight cache lifetime: one day, derived from `SECS_PER_DAY`
    // (config.rs) rather than a re-stated literal.
    if let Ok(max_age) = HeaderValue::from_str(&SECS_PER_DAY.to_string()) {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_MAX_AGE, max_age);
    }
    Some(response)
}

/// The exact allow-list for the credential on this request: the API
/// key's registered origins, or the origins of the key that minted the
/// Bearer upload JWT. Empty when the request carries no identifiable
/// credential, the key is unknown/revoked, or the JWT carries no key id.
async fn allowed_origins_for_request(
    db: &Db,
    headers: &HeaderMap,
) -> open_drive_core::error::AppResult<HashSet<String>> {
    if let Some(key) = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
    {
        let key_hash = sha256_hex(key.as_bytes());
        return origins_for_key_hash(db, &key_hash).await;
    }
    if let Some(token) = bearer_token(headers)
        && let Some(key_id) = upload_jwt_api_key_id(&token)
    {
        return origins_for_key_id(db, &key_id).await;
    }
    Ok(HashSet::new())
}

/// The `Bearer <token>` value of the `Authorization` header, if any.
fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::to_string)
}

/// The `api_key_id` claim of a minted upload JWT, read from the
/// unverified payload (see the module docs: CORS reflection only, never
/// authentication). `None` when the token is not a three-part JWT or
/// carries no such claim.
fn upload_jwt_api_key_id(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    value
        .get("api_key_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

/// Registered origins for one API key, by its stored hash. Empty when
/// the key is unknown or revoked.
async fn origins_for_key_hash(
    db: &Db,
    key_hash: &str,
) -> open_drive_core::error::AppResult<HashSet<String>> {
    let origins: Option<String> = sqlx::query_scalar(
        "SELECT origins FROM api_keys WHERE key_hash = ? AND revoked_at IS NULL",
    )
    .bind(key_hash)
    .fetch_optional(db.pool())
    .await?;
    Ok(origins.map(|raw| parse_origins(&raw)).unwrap_or_default())
}

/// Registered origins for one API key, by its id. Empty when the key is
/// unknown or revoked.
async fn origins_for_key_id(
    db: &Db,
    key_id: &str,
) -> open_drive_core::error::AppResult<HashSet<String>> {
    let origins: Option<String> =
        sqlx::query_scalar("SELECT origins FROM api_keys WHERE id = ? AND revoked_at IS NULL")
            .bind(key_id)
            .fetch_optional(db.pool())
            .await?;
    Ok(origins.map(|raw| parse_origins(&raw)).unwrap_or_default())
}

/// Union of every non-revoked key's registered origins (preflight only).
async fn all_key_origins(db: &Db) -> open_drive_core::error::AppResult<HashSet<String>> {
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT origins FROM api_keys WHERE revoked_at IS NULL")
            .fetch_all(db.pool())
            .await?;
    Ok(rows.iter().flat_map(|raw| parse_origins(raw)).collect())
}

/// Split a comma-separated `origins` column value into an origin set.
/// Blank entries are dropped; entries are matched exactly (including
/// scheme and port — `https://app.example.com` never matches
/// `https://app.example.com:8443`).
fn parse_origins(raw: &str) -> HashSet<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty())
        .map(str::to_string)
        .collect()
}

/// Reflect one allowed origin on a response, with `Vary: Origin` so
/// caches never serve one origin's CORS headers to another.
fn set_allow_origin(response: &mut Response, origin: &str) {
    if let Ok(value) = HeaderValue::from_str(origin) {
        response
            .headers_mut()
            .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        response
            .headers_mut()
            .append(header::VARY, HeaderValue::from_static("Origin"));
    }
}

/// App-wide security + cache headers (§2.21/§2.22).
///
/// - CSP: the SPA gets a same-origin policy (WASM needs
///   `'wasm-unsafe-eval'` and Trunk's inline bootstrap module
///   script needs `'unsafe-inline'` (without it the SPA never
///   mounts — e2e run 50018518332, 79 UI tests blank); Leptos inline styles need
///   `style-src 'unsafe-inline'`); API JSON gets `default-src
///   'none'`. The share-preview embed (`/s/...`) sets its own
///   `frame-ancestors` and is exempt, as before.
/// - `X-Content-Type-Options: nosniff` everywhere (uploaded files
///   must never be sniffed into HTML on the app origin).
/// - `Referrer-Policy: strict-origin-when-cross-origin`,
///   `Permissions-Policy` denying camera/mic/geolocation (the app
///   uses none of them; Live is an external join link).
/// - HSTS when the configured public URL is https.
/// - Cache: API responses `private, no-store`; fingerprinted
///   static assets immutable for a year; HTML `no-cache` so a new
///   deploy is picked up immediately. Handlers that set their own
///   `Cache-Control` (thumbnails, avatars) keep it.
pub async fn security_headers(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_string();
    let is_preview = path.starts_with(PREVIEW_PATH_PREFIX);
    let is_api = path.starts_with("/api/");
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    if state.config.public_url.starts_with("https://")
        && let Ok(value) =
            HeaderValue::from_str(&format!("max-age={HSTS_MAX_AGE_SECS}; includeSubDomains"))
    {
        headers.insert(header::STRICT_TRANSPORT_SECURITY, value);
    }
    if !is_preview {
        let csp = if is_api {
            "default-src 'none'; frame-ancestors 'self'"
        } else {
            "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval';              style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:;              media-src 'self' blob:; connect-src 'self'; font-src 'self' data:;              frame-src 'self' blob:; object-src 'none'; base-uri 'self';              frame-ancestors 'self'"
        };
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(csp),
        );
    }
    if !headers.contains_key(header::CACHE_CONTROL) {
        let cache = if is_api {
            Some("private, no-store".to_string())
        } else if is_fingerprinted_asset(&path) {
            Some(format!(
                "public, max-age={STATIC_ASSET_CACHE_MAX_AGE_SECS}, immutable"
            ))
        } else if path.ends_with(".html") || !path.contains('.') {
            Some("no-cache".to_string())
        } else {
            None
        };
        if let Some(cache) = cache
            && let Ok(value) = HeaderValue::from_str(&cache)
        {
            headers.insert(header::CACHE_CONTROL, value);
        }
    }
    response
}

/// Trunk fingerprints bundle assets as `name-<hash>.js|wasm|css`;
/// only those may be cached immutably. Plain copied files
/// (favicon, locales) keep default revalidation.
fn is_fingerprinted_asset(path: &str) -> bool {
    let Some(file) = path.rsplit('/').next() else {
        return false;
    };
    let Some((stem, ext)) = file.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "js" | "wasm" | "css")
        && stem.rsplit_once('-').is_some_and(|(_, hash)| {
            // wasm-bindgen appends `_bg` to the fingerprinted stem.
            let hash = hash.strip_suffix("_bg").unwrap_or(hash);
            hash.len() >= 8 && hash.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

/// Observability + timeout middleware (§2.21/§2.23): counts every
/// response for `/metrics`, emits one structured access-log line
/// (method, path without query — query strings can carry share
/// tokens — status, duration, request id), and bounds JSON API
/// requests by [`HTTP_REQUEST_TIMEOUT_SECS`]. Uploads, downloads
/// and media streaming are exempt from the timeout: a 10 GiB tus
/// upload or a video range request must not be cut at 60 s.
pub async fn observability(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let started = std::time::Instant::now();
    let response = if timeout_applies(&path) {
        match tokio::time::timeout(
            std::time::Duration::from_secs(HTTP_REQUEST_TIMEOUT_SECS),
            next.run(request),
        )
        .await
        {
            Ok(response) => response,
            Err(_) => {
                tracing::warn!(method = %method, path = %path, "request timed out");
                let mut response = Response::builder()
                    .status(StatusCode::SERVICE_UNAVAILABLE)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(
                        "{\"error\":{\"code\":\"unavailable\",\"message\":\"unavailable\"}}",
                    ))
                    .expect("timeout response must build");
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
                response
            }
        }
    } else {
        next.run(request).await
    };
    let status = response.status().as_u16();
    state.metrics.record(status);
    tracing::info!(
        method = %method,
        path = %path,
        status,
        duration_ms = started.elapsed().as_millis() as u64,
        "http request"
    );
    response
}

/// Whether the JSON-API timeout applies to `path`.
fn timeout_applies(path: &str) -> bool {
    if !path.starts_with("/api/v1/") {
        return false;
    }
    // Streaming / large-body endpoints are exempt (see above).
    const EXEMPT_SUFFIXES: &[&str] = &[
        "/content",
        "/download",
        "/print",
        "/thumbnail",
        "/avatar",
        "/cover",
        "/export",
    ];
    if path.contains("/uploads") || path.ends_with("/files") && path.contains("bulk") {
        return false;
    }
    !EXEMPT_SUFFIXES.iter().any(|suffix| path.ends_with(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_parse_and_match_exactly() {
        let origins = parse_origins("https://app.example.com, http://localhost:5173 , ,");
        assert!(origins.contains("https://app.example.com"));
        assert!(origins.contains("http://localhost:5173"));
        assert_eq!(origins.len(), 2);
        // Scheme and port are part of the origin: no fuzzy matching.
        assert!(!origins.contains("https://app.example.com:8443"));
        assert!(!origins.contains("http://app.example.com"));
    }

    #[test]
    fn upload_jwt_claim_is_read_without_verification() {
        // Header.payload.signature with payload {"api_key_id": "key-1"}.
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(r#"{"api_key_id":"key-1","kind":"upload"}"#);
        let token = format!("eyJhbGciOiJIUzI1NiJ9.{payload}.signature");
        assert_eq!(upload_jwt_api_key_id(&token).as_deref(), Some("key-1"));
        assert_eq!(upload_jwt_api_key_id("not-a-jwt"), None);
        assert_eq!(upload_jwt_api_key_id("a.b"), None);
        let no_claim =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(r#"{"kind":"upload"}"#);
        assert_eq!(upload_jwt_api_key_id(&format!("h.{no_claim}.s")), None);
    }

    #[test]
    fn fingerprinted_assets_are_detected() {
        assert!(is_fingerprinted_asset("/open-drive-frontend-1a2b3c4d5e.js"));
        assert!(is_fingerprinted_asset("/app-abcdef12_bg.wasm"));
        assert!(!is_fingerprinted_asset("/favicon.svg"));
        assert!(!is_fingerprinted_asset("/locales/en.json"));
        assert!(!is_fingerprinted_asset("/index.html"));
    }

    #[test]
    fn timeout_exempts_streaming_endpoints() {
        assert!(timeout_applies("/api/v1/posts"));
        assert!(timeout_applies("/api/v1/libraries/abc/members"));
        assert!(!timeout_applies("/api/v1/files/abc/content"));
        assert!(!timeout_applies("/api/v1/files/abc/download"));
        assert!(!timeout_applies("/api/v1/uploads/abc"));
        assert!(!timeout_applies("/healthz"));
        assert!(!timeout_applies("/libraries/abc"));
    }

    #[test]
    fn bearer_token_parsing_accepts_only_the_bearer_scheme() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer token-123"),
        );
        assert_eq!(bearer_token(&headers).as_deref(), Some("token-123"));
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Basic dXNlcjpwYXNz"),
        );
        assert_eq!(bearer_token(&headers), None);
    }
}
