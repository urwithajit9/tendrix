#!/bin/sh
# Restores the newest backup (the off-site copy when BACKUP_OFFSITE is set,
# since that is the one that matters in a disaster) into a throwaway database
# and checks it against the live one (P3-T11).
set -eu

: "${BACKUP_PASSPHRASE:?set BACKUP_PASSPHRASE}"
DIR=${BACKUP_LOCAL_DIR:-/backups}
export PGHOST="${PGHOST:-postgres}" PGUSER="${POSTGRES_USER}" PGPASSWORD="${POSTGRES_PASSWORD}" PGDATABASE="${POSTGRES_DB}"
SCRATCH=$(mktemp -d); TMPDB="restore_test_$$"
trap 'psql -qd postgres -c "drop database if exists $TMPDB" >/dev/null 2>&1 || true; rm -rf "$SCRATCH"' EXIT

dec() { openssl enc -d -aes-256-cbc -pbkdf2 -iter 600000 -pass env:BACKUP_PASSPHRASE; }
fail() { echo "restore-test: FAIL $*" >&2; exit 1; }

if [ -n "${BACKUP_OFFSITE:-}" ]; then
    latest=$(rclone lsf --files-only --include '*.dump.enc' "$BACKUP_OFFSITE" | sort | tail -n 1)
    [ -n "$latest" ] || fail "no backup at $BACKUP_OFFSITE"
    stamp=${latest%.dump.enc}
    rclone copy --include "$stamp.*" "$BACKUP_OFFSITE" "$SCRATCH"
    src=$SCRATCH
else
    src=$DIR
    latest=$(ls "$src" | grep '\.dump\.enc$' | sort | tail -n 1 || true)
    [ -n "$latest" ] || fail "no backup in $src"
    stamp=${latest%.dump.enc}
fi
echo "restore-test: restoring $stamp"

dec < "$src/$stamp.dump.enc" > "$SCRATCH/db.dump" || fail "cannot decrypt the dump (wrong passphrase?)"
dec < "$src/$stamp.ca.tar.enc" > "$SCRATCH/ca.tar" || fail "cannot decrypt the CA archive"
tar -tf "$SCRATCH/ca.tar" > "$SCRATCH/ca.list" || fail "cannot read the CA archive"
grep -q 'intermediate.key' "$SCRATCH/ca.list" || fail "the CA archive has no intermediate.key"
if grep -q 'root.key' "$SCRATCH/ca.list"; then fail "root.key is in the backup"; fi

psql -qd postgres -c "create database $TMPDB"
# TimescaleDB's documented restore procedure.
psql -qd "$TMPDB" -c "create extension if not exists timescaledb" -c "select timescaledb_pre_restore()" >/dev/null
pg_restore -d "$TMPDB" --no-owner "$SCRATCH/db.dump" || fail "pg_restore failed"
psql -qd "$TMPDB" -c "select timescaledb_post_restore()" >/dev/null

q() { psql -d "$1" -Atc "$2"; }
tables=$(q "$TMPDB" "select count(*) from information_schema.tables where table_schema='public'")
live_tables=$(q "$PGDATABASE" "select count(*) from information_schema.tables where table_schema='public'")
[ "$tables" -gt 0 ] && [ "$tables" = "$live_tables" ] || fail "tables: restored $tables, live $live_tables"
hyper=$(q "$TMPDB" "select count(*) from timescaledb_information.hypertables")
live_hyper=$(q "$PGDATABASE" "select count(*) from timescaledb_information.hypertables")
[ "$hyper" -gt 0 ] && [ "$hyper" = "$live_hyper" ] || fail "hypertables: restored $hyper, live $live_hyper"
# A query through each hypertable, which fails if its chunks did not come back.
for h in $(q "$TMPDB" "select hypertable_name from timescaledb_information.hypertables"); do
    q "$TMPDB" "select count(*) from \"$h\"" >/dev/null || fail "cannot query hypertable $h"
done
echo "restore-test: PASS $stamp ($tables tables, $hyper hypertables)"
