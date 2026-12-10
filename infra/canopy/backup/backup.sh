#!/bin/sh
# Daily encrypted backup of the database and the CA (P3-T11, spec 07 §7.1).
#
#   backup.sh once   one backup now
#   backup.sh loop   one now, then one every 24 h (the compose service)
#
# What is saved: a pg_dump (custom format; restored with timescaledb_pre/post_restore,
# see restore-test.sh) and the CA directory MINUS root.key. root.key is meant to
# live off this machine; putting it next to the data it protects would undo that.
# Everything is encrypted with AES-256 (BACKUP_PASSPHRASE) before it leaves the
# container. Keep that passphrase somewhere that is not this VPS.
#
# shortcut: openssl enc is unauthenticated (corruption is caught by pg_restore/tar,
# tampering is not); upgrade to age when it is in the base image.
set -eu

: "${BACKUP_PASSPHRASE:?set BACKUP_PASSPHRASE}"
DIR=${BACKUP_LOCAL_DIR:-/backups}
KEEP_DAYS=${BACKUP_KEEP_DAYS:-30}
CA_DIR=${CANOPY_CA_DIR:-/canopy-ca}
export PGHOST="${PGHOST:-postgres}" PGUSER="${POSTGRES_USER}" PGPASSWORD="${POSTGRES_PASSWORD}" PGDATABASE="${POSTGRES_DB}"

enc() { openssl enc -aes-256-cbc -pbkdf2 -iter 600000 -salt -pass env:BACKUP_PASSPHRASE; }

once() {
    stamp=$(date -u +%Y%m%dT%H%M%SZ)
    mkdir -p "$DIR"
    db="$DIR/tendrix-$stamp.dump.enc"
    ca="$DIR/tendrix-$stamp.ca.tar.enc"
    # `set -e` ignores a failing producer in a pipeline, so go through files.
    # Written under a temp name and renamed: a half-written file is never "the latest".
    pg_dump -Fc > "$db.raw"
    enc < "$db.raw" > "$db.part"; rm -f "$db.raw"
    tar -C "$CA_DIR" --exclude=root.key -cf "$ca.raw" .
    enc < "$ca.raw" > "$ca.part"; rm -f "$ca.raw"
    mv "$db.part" "$db"; mv "$ca.part" "$ca"
    echo "backup: wrote $db and $ca"

    if [ -n "${BACKUP_OFFSITE:-}" ]; then
        rclone copy --include "tendrix-$stamp.*" "$DIR" "$BACKUP_OFFSITE"
        rclone delete --min-age "${KEEP_DAYS}d" --include 'tendrix-*' "$BACKUP_OFFSITE"
        echo "backup: copied off-site to $BACKUP_OFFSITE"
    else
        echo "backup: WARNING BACKUP_OFFSITE is empty, so this backup is on the same machine as the data" >&2
    fi
    find "$DIR" -name 'tendrix-*' -mtime "+$KEEP_DAYS" -delete
    touch /tmp/last-ok
}

case "${1:-once}" in
    once) once ;;
    loop)
        while :; do
            # A failed backup is retried in an hour; the healthcheck goes red after 25 h without one.
            if sh "$0" once; then sleep 86400; else echo "backup: FAILED, retrying in 1 h" >&2; sleep 3600; fi
        done ;;
    *) echo "usage: backup.sh once|loop" >&2; exit 2 ;;
esac
