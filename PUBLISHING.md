# Publishing the Open Drive SDKs

Runbook for releasing the three server-side SDKs to their package
registries. Prepared 2026-12-12 (names verified available that day);
**nothing has been published yet** — the SDK READMEs and
[docs/integration.md](docs/integration.md) describe install-from-repo
as the current truth until the first release of each SDK.

| SDK | Registry | Package name | Source | First version |
|---|---|---|---|---|
| Node / TypeScript | npm | `open-drive` | `sdks/node` | 0.1.0 |
| Python | PyPI | `open-drive` (import `open_drive`) | `sdks/python` | 0.1.0 |
| PHP | Packagist | `aboudeif/open-drive` | `sdks/php` (via mirror repo, see below) | git tag `v0.1.0` |

SDK versions are independent of the server version (0.2.0) and of each
other. The repository copies stay the source of truth; registries only
distribute builds of them.

## Before any publish

1. CI is green on `main`, including the `sdk-node`, `sdk-php` and
   `sdk-python` jobs.
2. The version being published is the one in the package metadata
   (`sdks/node/package.json`, `sdks/python/pyproject.toml` +
   `open_drive/constants.py` `SDK_VERSION`; PHP has no version field —
   the git tag is the version).
3. Credentials are entered through the secure entry flow only — never
   pasted into chat, committed, or put in shell history files. Tokens
   are scoped to publishing the one package where the registry allows
   it.

## npm — `open-drive`

**Account needed:** an npm account (npmjs.com) with publish rights;
for automation, a granular access token scoped to the `open-drive`
package (or an automation token). 2FA on the account is strongly
recommended; `npm publish` will prompt for the OTP unless the token
bypasses it.

```sh
cd sdks/node
npm ci
npm test
npm pack --dry-run   # inspect the tarball contents one last time
npm publish          # publishConfig.access is already "public"
```

Verify in a clean directory: `npm install open-drive` and run the
README quickstart against a test server.

## PyPI — `open-drive`

**Account needed:** a PyPI account (pypi.org) with 2FA enabled (PyPI
requires it) and an API token. For the first upload the token must be
account-scoped (the project does not exist yet); afterwards, replace
it with a project-scoped token for `open-drive`.

```sh
cd sdks/python
python3 -m unittest discover          # 19 tests
python3 -m pip install build twine    # once, in a venv
python3 -m build                      # sdist + wheel into dist/
python3 -m twine check dist/*
python3 -m twine upload dist/*        # username __token__, password = API token
```

Verify in a clean venv: `pip install open-drive` and run the README
quickstart against a test server.

## Packagist — `aboudeif/open-drive`

**Packagist cannot publish `sdks/php` from this monorepo.**
Packagist.org requires `composer.json` at the root of the submitted
git repository (https://packagist.org/about) and explicitly does not
support installing packages from a repository subdirectory
(https://blog.packagist.com/installing-composer-packages-from-monorepos/);
subdirectory "multipackages" exist only on paid Private Packagist,
which would force consumers to add a private repository — wrong for a
public SDK. A consumer-side Composer `path` repository pointing at a
clone's `sdks/php` works today (documented in the SDK README); a
`vcs` repository pointing at this monorepo does not, for the same
root-`composer.json` reason.

**Recommended route: a read-only subtree-split mirror repo** (the
standard Symfony/TYPO3-style approach). This needs Abdullah's approval
first, because it creates a new repository and adds a CI workflow:

1. Create a public mirror repo (suggested name
   `aboudeif/open-drive-php-sdk`; the package name stays
   `aboudeif/open-drive` regardless), described as "[READ ONLY]
   subtree split of aboudeif/open-drive — issues and PRs there",
   issues disabled.
2. Add a GitHub Actions workflow to this repo that, on push to `main`
   and on SDK version tags, splits `sdks/php` (splitsh-lite or
   `git subtree split --prefix=sdks/php`) and pushes the split commit
   and the same tag to the mirror. It needs a PAT secret with write
   access to the mirror repo only.
3. Tag the first release `v0.1.0` (aligns with the other SDKs).
4. Log into packagist.org (GitHub login is easiest), submit the
   **mirror** repo URL, and enable the GitHub auto-update hook so new
   tags appear on Packagist automatically.
5. Verify in a clean project: `composer require aboudeif/open-drive`
   resolves and the README quickstart runs.

## Version bumps (later releases)

1. Bump the version in the package metadata (Node:
   `sdks/node/package.json` + lockfile via `npm install
   --package-lock-only`; Python: `sdks/python/pyproject.toml` **and**
   `open_drive/constants.py` `SDK_VERSION`; PHP: no file change, the
   new git tag is the version).
2. Note the change in the SDK README if behaviour changed; keep the
   three SDKs' surfaces in sync where the API allows.
3. Re-run that SDK's tests, then the registry command above. npm and
   PyPI versions are immutable once published — never re-publish the
   same version; bump instead. Packagist versions come from tags;
   never move a published tag.

## After the first publish of each SDK

Flip the install instructions from install-from-repo to the registry
command, keeping the repo route as the development alternative:

- `sdks/node/README.md` + `docs/integration.md`: `npm install open-drive`
- `sdks/python/README.md` + `docs/integration.md`: `pip install open-drive`
- `sdks/php/README.md` + `docs/integration.md`:
  `composer require aboudeif/open-drive` (only after the mirror +
  Packagist submission above is verified)
- Update this file's status table and doc 06 P-17 accordingly.
