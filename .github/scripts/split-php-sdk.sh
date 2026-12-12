#!/usr/bin/env bash
# Sync sdks/php to the read-only Packagist mirror repository.
#
# Why this exists: Packagist requires composer.json at the root of the
# submitted git repository and does not support monorepo subdirectories,
# so sdks/php is subtree-split into aboudeif/khetm-php-sdk and that
# mirror is what Packagist reads. This repository stays the source of
# truth; the mirror is generated output. See PUBLISHING.md.
#
# Modes:
#   * Default (push to main / manual dispatch with no input): split the
#     checked-out commit and force-update the mirror's main branch.
#     Force is safe and expected here: the mirror has no independent
#     history, every sync rewrites its tip as "split commit + README
#     notice commit", and nobody should commit to the mirror directly.
#   * Release (manual dispatch with RELEASE_TAG=vX.Y.Z): the matching
#     main-repo tag php-sdk-vX.Y.Z must already exist (created by a
#     human; this script never creates main-repo tags). The tagged
#     commit is split and pushed to the mirror as tag vX.Y.Z.
#     Mirror tags are create-only: if the tag already exists pointing at
#     a different tree the script fails instead of moving it, because
#     Packagist versions must never move. The mirror main branch is not
#     touched in this mode, so releasing an older hotfix cannot regress
#     it; main catches up on the next sdks/php push or a plain dispatch.
#
# Graceful skip: when MIRROR_TOKEN is unset/empty the script prints a
# GitHub Actions ::notice:: and exits 0 without pushing. That lets the
# workflow land before the secret is configured and keeps the job green
# instead of failing every sdks/php push until then.
#
# The token is only ever read from the environment and handed to git
# through a credential helper; it is never echoed, never put in a URL,
# and never written to .git/config.

set -euo pipefail

# --- Centralised constants (single place; the workflow trigger paths in
# --- .github/workflows/split-php-sdk.yml must match SDK_PREFIX). -------
readonly SDK_PREFIX="sdks/php"
readonly MIRROR_REPO="aboudeif/khetm-php-sdk"
readonly MIRROR_BRANCH="main"
readonly MAIN_TAG_PREFIX="php-sdk-"
readonly README_PATH="README.md"
# Marker identifying our read-only banner inside the mirror README, so
# re-syncs can recognise (and preserve) the existing notice. The
# legacy marker is the pre-rename (Open Drive) banner: it is still
# recognised, but a banner carrying it is replaced with the current
# DEFAULT_NOTICE below instead of being preserved, so the mirror's
# banner follows the rename on the next sync.
readonly NOTICE_MARKER="khetm-php-sdk:read-only-mirror"
readonly LEGACY_NOTICE_MARKER="open-drive-php-sdk:read-only-mirror"
# Fallback banner, used when the mirror has no README notice yet, and
# to replace a pre-rename banner (legacy marker above). Once the
# mirror carries a current notice, syncs preserve that exact text
# (see extract_existing_notice), so editing this string alone does not
# rewrite the mirror's banner.
readonly DEFAULT_NOTICE="> **READ ONLY mirror.** This repository is a subtree split of
> [\`sdks/php\`](https://github.com/aboudeif/khetm/tree/main/sdks/php)
> from [aboudeif/khetm](https://github.com/aboudeif/khetm),
> published for Packagist as \`aboudeif/khetm\`. Do not open issues
> or pull requests here — use the main repository. Changes pushed here
> directly will be overwritten by the next sync.
<!-- ${NOTICE_MARKER} -->"

# Remote URL: overridable only so the script can be exercised against a
# local bare repository in tests. Production always uses GitHub HTTPS.
# KHETM_MIRROR_REMOTE is the current override; the pre-rename
# OPEN_DRIVE_MIRROR_REMOTE is still accepted as a legacy fallback.
readonly MIRROR_REMOTE_OVERRIDE="${KHETM_MIRROR_REMOTE:-${OPEN_DRIVE_MIRROR_REMOTE:-}}"
readonly MIRROR_REMOTE="${MIRROR_REMOTE_OVERRIDE:-https://github.com/${MIRROR_REPO}.git}"
readonly RELEASE_TAG="${RELEASE_TAG:-}"

notice() { echo "::notice::$*"; }
fail() { echo "::error::$*" >&2; exit 1; }

# --- Graceful skip when the secret is not configured yet. --------------
if [ -z "${MIRROR_TOKEN:-}" ] && [ -z "${MIRROR_REMOTE_OVERRIDE}" ]; then
  notice "MIRROR_TOKEN secret is not configured; skipping PHP SDK mirror sync to ${MIRROR_REPO}. Add the secret (see PUBLISHING.md) to enable syncing."
  exit 0
fi

# git wrapper for mirror operations: injects the token via a credential
# helper reading the environment, so the secret never appears in argv,
# URLs or config. With a local test remote no credential is needed.
mirror_git() {
  if [ -n "${MIRROR_REMOTE_OVERRIDE}" ]; then
    git "$@"
  else
    git -c credential.helper='!f() { echo username=x-access-token; echo "password=$MIRROR_TOKEN"; }; f' "$@"
  fi
}

# --- Resolve the commit to split. ---------------------------------------
if [ -n "${RELEASE_TAG}" ]; then
  case "${RELEASE_TAG}" in
    v[0-9]*.[0-9]*.[0-9]*) ;;
    *) fail "RELEASE_TAG '${RELEASE_TAG}' must look like vX.Y.Z (the mirror/Packagist version)." ;;
  esac
  main_tag="${MAIN_TAG_PREFIX}${RELEASE_TAG}"
  git rev-parse -q --verify "refs/tags/${main_tag}^{commit}" >/dev/null \
    || fail "Main-repo tag ${main_tag} not found. Create and push it first (git tag ${main_tag} && git push origin ${main_tag}); this workflow never creates main-repo tags."
  source_commit="$(git rev-parse "refs/tags/${main_tag}^{commit}")"
else
  source_commit="$(git rev-parse HEAD)"
fi

# --- Split the SDK subtree. ---------------------------------------------
# git subtree split rewrites history so SDK_PREFIX becomes the root;
# the resulting commit's tree is exactly the sdks/php contents
# (composer.json, README.md, LICENSE, src/, tests/ at the top level).
split_commit="$(git subtree split --quiet --prefix="${SDK_PREFIX}" "${source_commit}")"
[ -n "${split_commit}" ] || fail "git subtree split produced no commit for ${SDK_PREFIX} at ${source_commit}."
echo "Split ${SDK_PREFIX} at ${source_commit} -> ${split_commit}"

# --- Preserve the mirror's existing README notice. ----------------------
# The mirror README carries a read-only banner that the source README
# does not. A plain split push would erase it, so every sync re-adds
# the banner: prefer the exact text already on the mirror (everything
# before its first '# ' heading, when it looks like a read-only
# notice), otherwise fall back to DEFAULT_NOTICE. A pre-rename banner
# (legacy marker) is recognised but replaced with DEFAULT_NOTICE.
extract_existing_notice() {
  local mirror_readme
  mirror_readme="$(git show "refs/mirror-sync/${MIRROR_BRANCH}:${README_PATH}" 2>/dev/null)" || return 1
  # Print lines up to (not including) the first top-level heading.
  printf '%s\n' "${mirror_readme}" | awk '/^# /{exit} {print}'
}

notice_text="${DEFAULT_NOTICE}"
if mirror_git ls-remote --exit-code "${MIRROR_REMOTE}" "refs/heads/${MIRROR_BRANCH}" >/dev/null 2>&1; then
  mirror_git fetch --quiet --force "${MIRROR_REMOTE}" \
    "refs/heads/${MIRROR_BRANCH}:refs/mirror-sync/${MIRROR_BRANCH}" \
    || fail "Could not fetch ${MIRROR_BRANCH} from ${MIRROR_REPO}; check that MIRROR_TOKEN is a fine-grained PAT scoped to that repository with Contents: Read and write."
  existing_notice="$(extract_existing_notice || true)"
  # Trim trailing blank lines so re-adding the banner is stable.
  existing_notice="$(printf '%s' "${existing_notice}" | sed -e :a -e '/^\n*$/{$d;N;ba}')"
  if printf '%s' "${existing_notice}" | grep -qF "${LEGACY_NOTICE_MARKER}"; then
    # Pre-rename banner: recognised via the legacy marker, but not
    # preserved — fall through with DEFAULT_NOTICE so the mirror
    # banner carries the Khetm names/URLs after the rename.
    echo "Replacing the mirror's pre-rename README read-only notice."
  elif printf '%s' "${existing_notice}" | grep -qiE 'read[ -]only'; then
    notice_text="${existing_notice}"
    echo "Preserving the mirror's existing README read-only notice."
  fi
elif [ -z "${MIRROR_REMOTE_OVERRIDE}" ]; then
  # ls-remote failing against GitHub means bad token / no access, not an
  # empty mirror (an empty repo still answers ls-remote successfully).
  # Fail loudly rather than guessing and overwriting blindly. The
  # mirror branch existing is verified again below before any push.
  if ! mirror_git ls-remote "${MIRROR_REMOTE}" >/dev/null 2>&1; then
    fail "Cannot reach ${MIRROR_REPO}; check that MIRROR_TOKEN is a fine-grained PAT scoped to that repository with Contents: Read and write."
  fi
  echo "Mirror has no ${MIRROR_BRANCH} branch yet; using the default README notice."
fi

# --- Build the mirror commit: split tree + banner on README. ------------
work_dir="$(mktemp -d)"
trap 'rm -rf "${work_dir}"' EXIT
export GIT_INDEX_FILE="${work_dir}/index"

git read-tree "${split_commit}"
git show "${split_commit}:${README_PATH}" > "${work_dir}/readme-source.md" \
  || fail "${SDK_PREFIX}/${README_PATH} missing at ${source_commit}; cannot build mirror README."
{
  printf '%s\n\n' "${notice_text}"
  cat "${work_dir}/readme-source.md"
} > "${work_dir}/readme-mirror.md"
readme_blob="$(git hash-object -w "${work_dir}/readme-mirror.md")"
git update-index --cacheinfo "100644,${readme_blob},${README_PATH}"
mirror_tree="$(git write-tree)"
unset GIT_INDEX_FILE

# Deterministic identity/dates (taken from the split commit) so
# re-running a sync of the same source yields the identical mirror
# commit and the force-push is a no-op instead of churn.
split_date="$(git show -s --format=%cI "${split_commit}")"
export GIT_AUTHOR_NAME="github-actions[bot]"
export GIT_AUTHOR_EMAIL="41898282+github-actions[bot]@users.noreply.github.com"
export GIT_COMMITTER_NAME="${GIT_AUTHOR_NAME}"
export GIT_COMMITTER_EMAIL="${GIT_AUTHOR_EMAIL}"
export GIT_AUTHOR_DATE="${split_date}"
export GIT_COMMITTER_DATE="${split_date}"

short_source="$(git rev-parse --short "${source_commit}")"
mirror_commit="$(git commit-tree "${mirror_tree}" -p "${split_commit}" \
  -m "chore: sync ${SDK_PREFIX} from aboudeif/khetm@${short_source}" \
  -m "Generated subtree split for Packagist; do not edit the mirror directly. The README read-only notice is re-added on top of the split tree by .github/scripts/split-php-sdk.sh.")"
echo "Mirror commit: ${mirror_commit} (tree ${mirror_tree})"

# --- Push. ---------------------------------------------------------------
if [ -n "${RELEASE_TAG}" ]; then
  # Create-only tag push: refuse to move an existing mirror tag.
  existing_tag_commit="$(mirror_git ls-remote "${MIRROR_REMOTE}" "refs/tags/${RELEASE_TAG}" | awk '{print $1}')"
  if [ -n "${existing_tag_commit}" ]; then
    # Annotated tags report the tag object; compare peeled trees via a
    # fetch so "same release re-run" is a success, anything else fails.
    mirror_git fetch --quiet --force "${MIRROR_REMOTE}" \
      "refs/tags/${RELEASE_TAG}:refs/mirror-sync/tag-${RELEASE_TAG}" \
      || fail "Mirror tag ${RELEASE_TAG} exists but could not be fetched for comparison."
    existing_tree="$(git rev-parse "refs/mirror-sync/tag-${RELEASE_TAG}^{tree}")"
    if [ "${existing_tree}" = "${mirror_tree}" ]; then
      notice "Mirror tag ${RELEASE_TAG} already exists with identical contents; nothing to do."
      exit 0
    fi
    fail "Mirror tag ${RELEASE_TAG} already exists with different contents. Packagist versions must never move; bump the version and tag a new release instead."
  fi
  mirror_git push "${MIRROR_REMOTE}" "${mirror_commit}:refs/tags/${RELEASE_TAG}" \
    || fail "Failed to push tag ${RELEASE_TAG} to ${MIRROR_REPO}; check MIRROR_TOKEN scope (Contents: Read and write on that repository only)."
  notice "Pushed mirror tag ${RELEASE_TAG} to ${MIRROR_REPO}. Packagist will pick it up via its GitHub auto-update hook."
else
  # Force-update: the mirror is generated output with no independent
  # history (see header). Tags on the mirror are never touched here.
  mirror_git push --force "${MIRROR_REMOTE}" "${mirror_commit}:refs/heads/${MIRROR_BRANCH}" \
    || fail "Failed to push ${MIRROR_BRANCH} to ${MIRROR_REPO}; check MIRROR_TOKEN scope (Contents: Read and write on that repository only)."
  notice "Synced ${SDK_PREFIX} to ${MIRROR_REPO} ${MIRROR_BRANCH} (${mirror_commit})."
fi
