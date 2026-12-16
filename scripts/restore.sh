#!/bin/sh
# Khetm restore (§2.23). Verifies the backup manifest, then
# restores database + blobs into the target data directory.
#
# STOP THE SERVER FIRST. Restoring over a running server's data
# directory will corrupt state; this script refuses to guess.
#
# Usage:
#   scripts/restore.sh <backup-dir> [target-data-dir]
# The restored database is written as khetm.db; point
# KHETM_DATABASE_URL at it (sqlite://<target>/khetm.db).
set -eu

BACKUP_DIR="${1:?usage: restore.sh <backup-dir> [target-data-dir]}"
TARGET_DIR="${2:-./data}"

[ -f "$BACKUP_DIR/khetm.db" ] || { echo "restore: no khetm.db in $BACKUP_DIR" >&2; exit 1; }
if [ -f "$BACKUP_DIR/MANIFEST.sha256" ]; then
  echo "restore: verifying manifest"
  ( cd "$BACKUP_DIR" && sha256sum -c MANIFEST.sha256 >/dev/null )
  echo "restore: manifest OK"
else
  echo "restore: WARNING no MANIFEST.sha256; restoring unverified" >&2
fi

mkdir -p "$TARGET_DIR/blobs" "$TARGET_DIR/staging"
cp "$BACKUP_DIR/khetm.db" "$TARGET_DIR/khetm.db"
# Stale WAL/SHM from the old database must never pair with the
# restored file.
rm -f "$TARGET_DIR/khetm.db-wal" "$TARGET_DIR/khetm.db-shm"
if [ -d "$BACKUP_DIR/blobs" ]; then
  cp -a "$BACKUP_DIR/blobs/." "$TARGET_DIR/blobs/"
fi
echo "restore: complete into $TARGET_DIR"
echo "restore: start the server with KHETM_DATABASE_URL=sqlite://$TARGET_DIR/khetm.db"
echo "restore: then run scripts/smoke-test.sh against it"
