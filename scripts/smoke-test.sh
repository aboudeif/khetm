#!/bin/sh
# Khetm production smoke test (§2.23): liveness, readiness,
# anonymous public surface, and (when credentials are supplied)
# an authenticated round-trip. Read-only except for the optional
# login session it creates.
#
# Usage:
#   BASE_URL=https://khetm.example.com scripts/smoke-test.sh
#   SMOKE_EMAIL=... SMOKE_PASSWORD=... BASE_URL=... scripts/smoke-test.sh
set -eu

BASE_URL="${BASE_URL:-http://127.0.0.1:3000}"
fail=0
check() {
  desc="$1"; shift
  if "$@" >/dev/null 2>&1; then
    echo "ok   $desc"
  else
    echo "FAIL $desc" >&2
    fail=1
  fi
}

check "GET /healthz" curl -fsS "$BASE_URL/healthz"
check "GET /readyz" curl -fsS "$BASE_URL/readyz"
check "anonymous Discover feed" curl -fsS "$BASE_URL/api/v1/feed/discover"
check "anonymous public libraries" curl -fsS "$BASE_URL/api/v1/libraries"
check "frontend index" curl -fsS "$BASE_URL/"
# Private surface must refuse anonymous callers.
code="$(curl -s -o /dev/null -w '%{http_code}' "$BASE_URL/api/v1/me" || echo 000)"
if [ "$code" = "401" ] || [ "$code" = "403" ]; then
  echo "ok   anonymous /me refused ($code)"
else
  echo "FAIL anonymous /me returned $code (expected 401/403)" >&2
  fail=1
fi
# Metrics must never be public: 404 (disabled) or 401 (token set).
code="$(curl -s -o /dev/null -w '%{http_code}' "$BASE_URL/metrics" || echo 000)"
if [ "$code" = "404" ] || [ "$code" = "401" ]; then
  echo "ok   /metrics not public ($code)"
else
  echo "FAIL /metrics returned $code unauthenticated" >&2
  fail=1
fi

if [ -n "${SMOKE_EMAIL:-}" ] && [ -n "${SMOKE_PASSWORD:-}" ]; then
  jar="$(mktemp)"
  trap 'rm -f "$jar"' EXIT
  # Credentials travel in the request body only, never printed.
  if curl -fsS -c "$jar" -H 'Content-Type: application/json' \
      -d "{\"email\":\"$SMOKE_EMAIL\",\"password\":\"$SMOKE_PASSWORD\"}" \
      "$BASE_URL/api/v1/auth/login" >/dev/null; then
    echo "ok   login"
    check "authenticated /me" curl -fsS -b "$jar" "$BASE_URL/api/v1/me"
    check "authenticated notifications" curl -fsS -b "$jar" "$BASE_URL/api/v1/notifications"
  else
    echo "FAIL login" >&2
    fail=1
  fi
fi

[ "$fail" -eq 0 ] && echo "smoke: all checks passed" || echo "smoke: FAILURES above" >&2
exit "$fail"
