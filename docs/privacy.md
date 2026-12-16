# Khetm privacy — data, export, deletion, retention

## What is stored
Account (email, display name, argon2id password hash, profile,
settings), content you upload (bytes in the blob store, metadata
in SQLite), social activity (posts, comments, reactions, follows,
library memberships), notifications and preferences, sessions and
API keys (hashed), and an audit/activity log (actor, action,
target, IP/user-agent where recorded). File bytes are never in
the database and are served only through authorized handlers.

## Data export
Settings → Security → "Export my data (JSON)" or
`GET /api/v1/me/export` (session/API-JWT only, never an API key).
The export contains your profile and metadata sections (files,
folders, posts, comments, libraries, follows, blocks, shares,
contributions, API-key metadata, reports you filed), each capped
at 10,000 rows and flagged when truncated. File bytes are not
embedded — download originals through the normal endpoints.
Password/token hashes and other users' private data are never
included.

## Account deletion
Settings → Security → "Delete my account" or `DELETE /api/v1/me`
with password confirmation (session/API-JWT only). Deletion:
- revokes all sessions and deletes API keys;
- scrubs email, name, bio, website, avatar, settings and any
  2FA material; replaces the password hash with a random one;
- deletes notifications, preferences, follows, blocks,
  favorites and idempotency records;
- marks the account deleted so it can never authenticate again.
Content you published (posts, files, contributions, library
references) remains attributed to "Deleted user" so other
users' libraries and discussions are not destroyed. Delete
content first if you want it gone. The original email address
becomes available for a fresh signup.

## Retention
- Trash: permanently deletable after 30 days; hourly purge of
  expired trash.
- File versions: last 10 kept per file.
- Activity log: 180 days online, then archived exports.
- Notifications: kept until read-state cleanup by the user;
  deleted with the account.
- Idempotency records: 7 days.
- Backups: operator-controlled (see docs/operations.md);
  deleted data may persist in backups until they rotate —
  operators must document their backup retention to users.
- Moderation records (reports, actions, appeals) are retained
  for accountability; claimant contact details are visible to
  moderators only, never to the reported user.

## Operator duties
A deployment operator is the data controller for their instance:
publish a contact, a backup-retention period, and a lawful basis
as applicable; keep `KHETM_SECRET_KEY` and backups secure; TLS
is required in production mode by the server itself.
