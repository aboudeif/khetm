#!/bin/sh
# Khetm backup (§2.23): consistent SQLite snapshot + blob store copy
# + SHA-256 manifest. Safe to run while the server is up: SQLite's
# online backup API (via sqlite3 CLI or python3) never copies a
# torn database. Blobs are content-addressed and immutable, so a
# plain copy taken after the DB snapshot can only contain extra
# (unreferenced) blobs, never missing referenced ones — restore
# tolerates extras and the gc_blobs job reclaims them.
#
# Usage:
#   KHETM_DATA_DIR=/data KHETM_BACKUP_DIR=/backups scripts/backup.sh
# Defaults: data dir ./data, backup dir ./backups/<timestamp>.
set -eu

DATA_DIR="${KHETM_DATA_DIR:-./data}"
DB_FILE="${KHETM_DB_FILE:-$DATA_DIR/khetm.db}"
# Inherited deployments name the database open-drive.db.
if [ ! -f "$DB_FILE" ] && [ -f "$DATA_DIR/open-drive.db" ]; then
  DB_FILE="$DATA_DIR/open-drive.db"
fi
BLOB_DIR="${KHETM_BLOB_DIR:-$DATA_DIR/blobs}"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
BACKUP_DIR="${KHETM_BACKUP_DIR:-./backups}/khetm-$STAMP"

[ -f "$DB_FILE" ] || { echo "backup: database not found: $DB_FILE" >&2; exit 1; }
mkdir -p "$BACKUP_DIR"

echo "backup: snapshotting $DB_FILE"
if command -v sqlite3 >/dev/null 2>&1; then
  sqlite3 "$DB_FILE" ".backup '$BACKUP_DIR/khetm.db'"
else
  python3 - "$DB_FILE" "$BACKUP_DIR/khetm.db" <<'PY'
import sqlite3, sys
src = sqlite3.connect(f"file:{sys.argv[1]}?mode=ro", uri=True)
dst = sqlite3.connect(sys.argv[2])
src.backup(dst)
dst.close(); src.close()
PY
fi

if [ -d "$BLOB_DIR" ]; then
  echo "backup: copying blobs from $BLOB_DIR"
  mkdir -p "$BACKUP_DIR/blobs"
  cp -a "$BLOB_DIR/." "$BACKUP_DIR/blobs/"
else
  echo "backup: no blob dir at $BLOB_DIR (skipping)" >&2
  mkdir -p "$BACKUP_DIR/blobs"
fi

# Manifest over every backed-up file, paths relative to BACKUP_DIR.
( cd "$BACKUP_DIR" && find . -type f ! -name MANIFEST.sha256 -print0 \
    | sort -z | xargs -0 sha256sum > MANIFEST.sha256 )
echo "backup: complete: $BACKUP_DIR"
echo "backup: verify with: (cd $BACKUP_DIR && sha256sum -c MANIFEST.sha256)"
