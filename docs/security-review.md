# Security & privacy review (Wave 3, §2.22)

Scope: auth/session, authorization on sensitive operations,
XSS/CSRF/SSRF/injection/upload validation, content-type/size
limits, storage/signed URLs, secrets/env validation, log/error
exposure, account deletion/retention/export, block/permission
surface. Findings with severity and remediation evidence.
"Verified" = code inspection + tests named; runtime/human checks
remain part of final verification, not claimed here.

## Findings fixed in Wave 3
| # | Severity | Finding | Remediation |
|---|---|---|---|
| S-1 | High | Uploaded HTML/SVG/JS could render inline from the app origin (stored XSS) via preview/content endpoints | `INLINE_UNSAFE_CONTENT_TYPES` forced to attachment in the shared download path (covers share links); `nosniff` on every response; CSP on app + API |
| S-2 | Medium | No security headers beyond frame-ancestors CSP | CSP (same-origin, wasm-unsafe-eval), nosniff, Referrer-Policy, Permissions-Policy, HSTS on https |
| S-3 | Medium | Production could start with ephemeral secret / http public URL silently | `KHETM_ENV=production` fails closed (secret ≥32 chars, https URL); all env validated at startup, values never echoed |
| S-4 | Medium | No account deletion or data export | Implemented with password confirmation, anonymization, capped export; session-only (API keys rejected) |
| S-5 | Low | `Config` derived `Debug` would print secrets if ever logged | Manual redacted `Debug`; regression test |
| S-6 | Low | Metrics/health could leak operational data | `/metrics` disabled unless token set, Bearer required, hash-compared; healthz carries version/env only |
| S-7 | Low | Duplicate post publication on retry/double-submit | Idempotency-Key claim protocol on `POST /posts` + frontend key |
| S-8 | High | Search snippets (`excerpt`/`name_highlight`: untrusted file name/content with server `<mark>` highlights) were rendered via `inner_html` unescaped in the header search box — stored XSS via a crafted file name/content (found in final §3.1 review; S-1 covered upload rendering, not this sink) | `escape_snippet_html` escapes all HTML metacharacters then restores only the exact `<mark>`/`</mark>` tags; unit test covers `onerror` payload and attribute-carrying mark lookalikes. This was the only `inner_html` sink in the frontend |

## Reviewed, already sound (evidence)
- **Auth/session**: argon2id (OWASP params), hashed session
  tokens, login rate limit + timing-equalized unknown-user path,
  suspension/deletion rejected on every credential, password
  change revokes other sessions, admin bootstrap never automatic.
- **Authorization**: centralized permission engine; all seven
  capabilities enforced; anonymous = Public read-only; API-key
  scopes + root-folder confinement (confinement now has
  integration tests); account surface rejects API keys.
- **CSRF**: double-submit cookie for cookie-authenticated
  mutations; Bearer/API-key are non-ambient and exempt by design.
- **SSRF**: the server never fetches user-supplied URLs (no HTTP
  client in the crates); live join URLs are https-only links,
  never fetched.
- **Injection**: parameterized SQL throughout (QueryBuilder binds;
  `AssertSqlSafe` only wraps static fragments + bound params);
  FTS queries sanitized with term caps; search input length-capped.
- **Upload validation**: magic-byte sniffing vs extension,
  decompression-bomb pixel/byte caps, size caps per surface
  (multipart/avatar/cover/tus), quota enforcement, staging
  separation, blob store 0o700 and never statically served.
- **Signed URLs / shares**: random 32-byte tokens, hashed storage
  where applicable, expiry + download limits, password option,
  revocation; share preview embed is the only frame-ancestors
  exception and is read-only bearer access.
- **Log/error exposure**: API errors are stable codes/keys only;
  access logs exclude query strings (share tokens); audit events
  carry metadata, never secrets or file contents.
- **Blocks**: enforced in permission engine, feeds, search,
  follows/comments/reactions, library invites, notifications
  (per-kind recipient tests added).

## Residual risks / accepted limitations
- API JWTs are not revocable before expiry (1 h) except by
  secret rotation, suspension or deletion.
- Root-confined keys may see metadata in activity/jobs/own-shares
  listings for outside nodes (nodes unreachable) — documented.
- No built-in error-tracking client; JSON log shipping is the
  operator hook (docs/operations.md).
- Windows package unsigned (docs/operations.md).
- Dependency audit runs in CI (`cargo audit` + `cargo deny`);
  a clean run is evidence at that commit, not a guarantee.
