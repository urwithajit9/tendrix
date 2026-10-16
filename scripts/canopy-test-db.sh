#!/usr/bin/env bash
# A throwaway PostgreSQL + TimescaleDB for the canopy-db tests.
#
# The stack's own database is deliberately not published to the host
# (infra/canopy/docker-compose.yml, and the test that keeps it that way), so
# the tests get their own container on a port nobody else uses. It holds no
# state worth keeping: `--down` and start again.
#
#   eval "$(./scripts/canopy-test-db.sh)"     # exports CANOPY_TEST_DATABASE_URL
#   ./scripts/canopy-test-db.sh --down
set -euo pipefail

NAME=tendrix-canopy-test-db
PORT=${CANOPY_TEST_DB_PORT:-55432}
IMAGE=timescale/timescaledb:2.18.2-pg16
PASSWORD=canopy-test

if [ "${1:-}" = "--down" ]; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    echo "removed $NAME" >&2
    exit 0
fi

if ! docker inspect -f '{{.State.Running}}' "$NAME" 2>/dev/null | grep -q true; then
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" \
        -e POSTGRES_PASSWORD="$PASSWORD" \
        -e POSTGRES_USER=canopy \
        -e POSTGRES_DB=canopy_test \
        -p "127.0.0.1:${PORT}:5432" \
        "$IMAGE" >/dev/null
    printf 'waiting for %s' "$NAME" >&2
    for _ in $(seq 1 60); do
        if docker exec "$NAME" pg_isready -U canopy -d canopy_test -q 2>/dev/null; then
            break
        fi
        printf '.' >&2
        sleep 1
    done
    printf '\n' >&2
fi

docker exec "$NAME" pg_isready -U canopy -d canopy_test -q \
    || { echo "$NAME did not become ready" >&2; exit 1; }

# Drop the databases earlier runs left behind.
#
# Every test makes its own database and none drops it: the container is
# disposable, so cleaning up per test would be ceremony. What that misses
# is that the container is *not* disposed of between runs — after a few
# days of work it had 608 databases and PostgreSQL was holding 1.6 GB,
# which is enough to make the test suite get itself OOM-killed on a
# 14 GB machine.
#
# Swept here rather than in each harness's `Drop`, because dropping a
# database needs a connection and `Drop` cannot await one — and because
# three harnesses would need three copies of it. Anything currently
# connected is skipped, so a parallel run is safe.
stale="$(docker exec "$NAME" psql -U canopy -d canopy_test -tAc "
    select datname from pg_database
    where datname like 'canopy_%' and datname <> 'canopy_test'
      and not exists (select 1 from pg_stat_activity where datid = oid)
" 2>/dev/null | tr -d '\r')"

if [ -n "$stale" ]; then
    count="$(printf '%s\n' "$stale" | wc -l)"
    printf '%s\n' "$stale" | while read -r db; do
        [ -n "$db" ] && docker exec "$NAME" dropdb -U canopy --if-exists "$db" 2>/dev/null
    done
    echo "dropped $count database(s) left by earlier runs" >&2
fi

echo "export CANOPY_TEST_DATABASE_URL=postgres://canopy:${PASSWORD}@127.0.0.1:${PORT}/canopy_test"
