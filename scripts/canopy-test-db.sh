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

echo "export CANOPY_TEST_DATABASE_URL=postgres://canopy:${PASSWORD}@127.0.0.1:${PORT}/canopy_test"
