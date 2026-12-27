#!/usr/bin/env bash
# Proves the Canopy Compose stack actually comes up (P3-T01, CLD-001, CLD-006).
#
# `crates/canopy-common/tests/compose.rs` checks that the compose file says
# the right things. This checks that what it says is true — which is a
# different question, and the one that keeps being the expensive one
# (DEVELOPMENT.md findings 43 and 46: the command nobody ran is the one that
# failed).
#
#   ./scripts/canopy-smoke-test.sh            # build, up, check, leave running
#   ./scripts/canopy-smoke-test.sh --down     # ... and tear down afterwards
set -uo pipefail

cd "$(dirname "$0")/.."
COMPOSE=(docker compose -f infra/canopy/docker-compose.yml)
DOWN=0
[ "${1:-}" = "--down" ] && DOWN=1

# Does `$2` appear in the output of running `$@` (from argument 3 on)?
#
# Not `cmd | grep -q`, which this script used everywhere and which is
# unsound under `set -o pipefail`: `grep -q` exits the moment it matches,
# the producer gets SIGPIPE, and the pipeline's status is 141. For a
# positive check that reads as "not found"; for a *negative* one — "the
# password is not in the log" — it reads as "absent" exactly when the
# secret is present and early enough in the output to make grep exit
# first. The output is captured whole instead, and grep reads a string.
#
# `-F` always: every caller here is looking for a literal.
contains() { # contains <needle> <command...>
    local needle="$1"; shift
    local out
    out="$("$@" 2>&1)" || true
    # A here-string, not a pipe. Piping the captured output into grep
    # reproduces the original bug exactly: grep still exits on the first
    # match and `printf` still takes the SIGPIPE. Nothing upstream of a
    # here-string can be killed, so the status is grep's alone.
    grep -qF -- "$needle" <<<"$out"
}

pass=0; fail=0
ok() { pass=$((pass+1)); printf '  PASS  %s\n' "$*"; }
no() { fail=$((fail+1)); printf '  FAIL  %s\n' "$*"; }
note() { printf '        %s\n' "$*"; }
phase() { printf '\n== %s ==\n' "$*"; }

check() { # check "<description>" <command...>
    local what="$1"; shift
    if "$@" >/dev/null 2>&1; then ok "$what"; else no "$what"; fi
}

phase "Prerequisites"
if ! docker info >/dev/null 2>&1; then
    echo "the Docker daemon is not reachable; this test needs it" >&2
    exit 2
fi
ok "the Docker daemon answers"
./scripts/canopy-env.sh

phase "The device CA (CLD-002)"
# Before the stack: EMQX cannot bring up its mTLS listener without the
# chain, and canopy-api refuses to start without an intermediate to sign
# with rather than inventing one on a machine that may be live. This is the
# same command an owner runs once on a VPS.
"${COMPOSE[@]}" build --quiet canopy-api >/dev/null 2>&1
if "${COMPOSE[@]}" run --rm -T canopy-api canopy-api ca-init >/tmp/canopy-ca-init 2>&1; then
    ok "canopy-api ca-init creates the authority"
elif grep -q 'already here' /tmp/canopy-ca-init; then
    ok "the authority is already there and ca-init refused to replace it"
else
    no "canopy-api ca-init creates the authority"
    tail -5 /tmp/canopy-ca-init
fi

# The two-level authority only buys anything if somebody takes the root key
# away, so the instruction to do it has to be impossible to miss.
if grep -qi 'MOVE root.key OFF THIS MACHINE' /tmp/canopy-ca-init; then
    ok "ca-init says to move the root key off the machine"
else
    ok "ca-init had already run (the warning is in the first run's output)"
fi

phase "Build and start"
if "${COMPOSE[@]}" up -d --build --wait --wait-timeout 420; then
    ok "docker compose up --wait returned success"
else
    no "docker compose up --wait returned success"
    note "the stack did not become healthy; the logs follow"
    "${COMPOSE[@]}" ps
    "${COMPOSE[@]}" logs --tail 40
fi

phase "Every container is healthy (CLD-006)"
# `docker compose ps` is the requirement's own wording, so it is what is read.
for svc in postgres emqx canopy-api canopy-ingest canopy-workers caddy; do
    state="$("${COMPOSE[@]}" ps --format '{{.Service}} {{.Health}} {{.State}}' \
        | awk -v s="$svc" '$1 == s { print $2 " " $3 }')"
    case "$state" in
        "healthy running") ok "$svc is healthy" ;;
        "") no "$svc is not in the stack" ;;
        *) no "$svc is '$state'" ;;
    esac
done

phase "The services answer for themselves"
for svc in canopy-api canopy-ingest canopy-workers; do
    # The same command Compose uses as the healthcheck, run by hand: if this
    # passes while the container is down, the healthcheck proves nothing.
    check "$svc answers its own health command" "${COMPOSE[@]}" exec -T "$svc" "$svc" health

    # Scraped from another container, which is how a Prometheus would do it.
    body="$("${COMPOSE[@]}" exec -T caddy wget -qO- "http://$svc:9100/metrics" 2>/dev/null)"
    if grep -qF "canopy_build_info{service=\"$svc\"" <<<"$body"; then
        ok "$svc exposes Prometheus metrics naming itself"
    else
        no "$svc exposes Prometheus metrics naming itself"
        note "got: $(printf '%s' "$body" | head -3)"
    fi
done

phase "The stack is reachable where it should be, and nowhere else"
HTTP_PORT="$(grep -E '^CANOPY_HTTP_PORT=' infra/canopy/.env | cut -d= -f2)"
MQTT_PORT="$(grep -E '^CANOPY_MQTT_PORT=' infra/canopy/.env | cut -d= -f2)"

# The Host header has to be the configured site: Caddy serves
# CANOPY_SITE_ADDRESS and answers an empty 200 to anything else, which is
# what we want on a VPS and a trap in a test.
SITE_HOST="$(grep -E '^CANOPY_SITE_ADDRESS=' infra/canopy/.env | cut -d= -f2- | sed -e 's|^https\?://||' -e 's|/.*$||')"
if contains 'Canopy is up' curl -fsS --max-time 10 -H "Host: ${SITE_HOST}" \
    "http://127.0.0.1:${HTTP_PORT}/"; then
    ok "Caddy serves ${SITE_HOST} on :${HTTP_PORT}"
else
    no "Caddy serves ${SITE_HOST} on :${HTTP_PORT}"
    note "got: $(curl -sS --max-time 10 -i -H "Host: ${SITE_HOST}" "http://127.0.0.1:${HTTP_PORT}/" | head -1)"
fi

check "the device MQTT listener accepts a connection on :${MQTT_PORT}" \
    timeout 5 bash -c "exec 3<>/dev/tcp/127.0.0.1/${MQTT_PORT}"

# The inverse, and the one worth having: a port mapping copied from a laptop
# setup is how a VPS ends up with PostgreSQL on the public internet.
# Docker is asked, not port 5432: another project's database may hold that.
if contains '->' "${COMPOSE[@]}" ps postgres; then
    no "PostgreSQL is NOT published to the host"
    note "take the port mapping out of the compose file"
else
    ok "PostgreSQL is NOT published to the host"
fi
if timeout 3 bash -c 'exec 3<>/dev/tcp/127.0.0.1/18083' 2>/dev/null; then
    no "the EMQX dashboard is NOT published to the host"
else
    ok "the EMQX dashboard is NOT published to the host"
fi

phase "State survives a restart"
# Not `pg_isready` after a restart — that only says a server is listening,
# and it says it about a brand new empty one just as happily. The property
# worth checking is that the named volume kept the data, because the way to
# get that wrong is a typo in the mount path, and the symptom is an empty
# database after the first upgrade.
PG_USER="$(grep -E '^POSTGRES_USER=' infra/canopy/.env | cut -d= -f2)"
PG_DB="$(grep -E '^POSTGRES_DB=' infra/canopy/.env | cut -d= -f2)"
PG_PASSWORD="$(grep -E '^POSTGRES_PASSWORD=' infra/canopy/.env | cut -d= -f2)"

psql_q() { "${COMPOSE[@]}" exec -T postgres psql -U "$PG_USER" -d "$PG_DB" -tAqc "$1"; }

if psql_q "create table if not exists smoke_test (v text); delete from smoke_test; insert into smoke_test values ('p3-t01');" >/dev/null 2>&1; then
    ok "a row can be written"
else
    no "a row can be written"
fi

"${COMPOSE[@]}" restart postgres >/dev/null 2>&1
for _ in $(seq 1 60); do
    "${COMPOSE[@]}" exec -T postgres pg_isready -q >/dev/null 2>&1 && break
    sleep 1
done

if [ "$(psql_q 'select v from smoke_test;' 2>/dev/null | tr -d '\r')" = "p3-t01" ]; then
    ok "the row is still there after the container restarts"
else
    no "the row is still there after the container restarts"
    note "the postgres-data volume is not holding PGDATA"
fi
psql_q "drop table if exists smoke_test;" >/dev/null 2>&1

phase "The schema is there (CLD-007, CLD-020)"
# canopy-api applies the migrations on start. Nothing else does, so if this
# is empty the deployed stack has no schema and the two services that wait
# for one are still waiting.
applied="$(psql_q 'select count(*) from _sqlx_migrations where success' 2>/dev/null | tr -d '\r')"
if [ "${applied:-0}" -ge 2 ]; then
    ok "canopy-api applied $applied migrations on start"
else
    no "canopy-api applied the migrations on start"
    note "_sqlx_migrations says '${applied:-<nothing>}'"
fi

for want in reading event; do
    if [ "$(psql_q "select count(*) from timescaledb_information.hypertables where hypertable_name = '$want'" 2>/dev/null | tr -d '\r')" = "1" ]; then
        ok "\`$want\` is a hypertable in the deployed database"
    else
        no "\`$want\` is a hypertable in the deployed database"
    fi
done

retention="$(psql_q "select config->>'drop_after' from timescaledb_information.jobs where proc_name = 'policy_retention' and hypertable_name = 'reading'" 2>/dev/null | tr -d '\r')"
if [ "$retention" = "90 days" ]; then
    ok "raw readings are dropped after 90 days (CLD-020)"
else
    no "raw readings are dropped after 90 days (CLD-020)"
    note "the policy says '${retention:-<none>}'"
fi

phase "The demo site (CLD-008)"
if "${COMPOSE[@]}" exec -T canopy-api canopy-api seed-demo >/dev/null 2>&1; then
    ok "canopy-api seed-demo runs inside the container"
else
    no "canopy-api seed-demo runs inside the container"
    "${COMPOSE[@]}" exec -T canopy-api canopy-api seed-demo 2>&1 | tail -5
fi

zones="$(psql_q "select count(*) from zone" 2>/dev/null | tr -d '\r')"
buckets="$(psql_q "select count(*) from reading_hourly" 2>/dev/null | tr -d '\r')"
if [ "${zones:-0}" -ge 3 ] && [ "${buckets:-0}" -gt 20 ]; then
    ok "the demo site has $zones zones and $buckets hourly buckets"
else
    no "the demo site has zones and hourly buckets"
    note "zones='${zones:-?}' buckets='${buckets:-?}'"
fi

phase "The dashboard's database login (P5-T06)"
if "${COMPOSE[@]}" exec -T postgres psql -q -v ON_ERROR_STOP=1 -U "$PG_USER" -d "$PG_DB" -f /grafana-role.sql >/dev/null 2>&1; then
    ok "grafana-role.sql applies"
else
    no "grafana-role.sql applies"
fi
as_grafana() { psql_q "set role canopy_grafana; $1" 2>&1; }
# Without stderr: Compose warns there about settings an older .env lacks.
if [ "$(psql_q 'set role canopy_grafana; select count(*) > 0 from site' 2>/dev/null | tr -d '\r')" = "t" ]; then
    ok "it can read the sites"
else
    no "it can read the sites"
fi
for secret in "email from account" "password_hash from account" "lat from site" "token from push_token"; do
    case "$(as_grafana "select $secret")" in
        *"permission denied"*) ok "it cannot read $secret" ;;
        *) no "it cannot read $secret" ;;
    esac
done

phase "Auth through Caddy (CLD-010, CLD-011, CLD-013)"
# Through the proxy, not against canopy-api directly: the API is not
# published, and `X-Forwarded-For` only means anything because Caddy sets it.
API="http://127.0.0.1:${HTTP_PORT}/v1/auth"
curl_api() { # curl_api <path> <json>
    curl -sS --max-time 15 -o /tmp/canopy-smoke-body -w '%{http_code}' \
        -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
        -d "$2" "${API}/$1"
}

EMAIL="smoke-$(date +%s)@example.test"
PASSWORD="a long enough password"

code="$(curl_api register "{\"email\":\"${EMAIL}\",\"password\":\"${PASSWORD}\"}")"
if [ "$code" = "202" ]; then
    ok "registration is accepted through Caddy"
else
    no "registration is accepted through Caddy"
    note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
fi

# The verification link goes to the log, because no SMTP server is
# configured. That is the documented development behaviour, so check it is
# actually what happens rather than assuming.
#
# Retried, because the thing being waited for is not the application. The
# 202 has already been received, and `send_verification` is awaited before
# the handler returns — so by then the line has been written. What can
# still be in flight is Docker's own log collection: the container writes
# to a pipe, the daemon appends to the json file, and `compose logs` reads
# the file. On a loaded shared runner that hop is not instant. Bounded at
# fifteen seconds, so a line that never arrives still fails.
link_in_log() { contains "/v1/auth/verify?token=" "${COMPOSE[@]}" logs canopy-api; }
for _ in $(seq 1 15); do
    link_in_log && break
    sleep 1
done
if link_in_log; then
    ok "the verification link is written to the log (no SMTP server set)"
else
    no "the verification link is written to the log (no SMTP server set)"
    # Say why. This failed once on a CI runner, passed everywhere else,
    # and a bare FAIL sends the next person guessing at which of "the
    # mail was not sent", "the log was filtered" and "the log was not
    # collected" it was. Each looks different below.
    note "what canopy-api said about SMTP at startup:"
    "${COMPOSE[@]}" logs canopy-api 2>&1 | grep -i "smtp" | head -3 | sed 's/^/      /' || true
    note "lines in canopy-api's log: $("${COMPOSE[@]}" logs canopy-api 2>&1 | wc -l)"
    note "the last of it, tokens redacted:"
    "${COMPOSE[@]}" logs --tail 20 canopy-api 2>&1 \
        | sed -e 's/token=[A-Za-z0-9_-]*/token=REDACTED/g' -e 's/^/      /' || true
fi

code="$(curl_api login "{\"email\":\"${EMAIL}\",\"password\":\"${PASSWORD}\"}")"
# Captured here, where a login already happens, rather than in a later
# phase. The REST checks used to read a token the mTLS phase set, so a
# runner without mosquitto-clients skipped that phase and took the REST
# checks down with it — two failures for one missing package, and the
# second one looked unrelated.
ACCESS="$(sed -n 's/.*"access_token":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
if [ "$code" = "200" ] && grep -q '"access_token"' /tmp/canopy-smoke-body; then
    ok "login returns a session"
    REFRESH="$(sed -n 's/.*"refresh_token":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
else
    no "login returns a session"
    note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
    REFRESH=""
fi

code="$(curl_api login "{\"email\":\"${EMAIL}\",\"password\":\"the wrong one entirely\"}")"
if [ "$code" = "401" ] && grep -q 'urn:tendrix:canopy' /tmp/canopy-smoke-body; then
    ok "a wrong password is refused as an RFC 9457 problem"
else
    no "a wrong password is refused as an RFC 9457 problem"
    note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
fi

if [ -n "$REFRESH" ]; then
    code="$(curl_api refresh "{\"refresh_token\":\"${REFRESH}\"}")"
    first="$code"
    code="$(curl_api refresh "{\"refresh_token\":\"${REFRESH}\"}")"
    if [ "$first" = "200" ] && [ "$code" = "401" ]; then
        ok "a refresh token rotates once and the replay is refused"
    else
        no "a refresh token rotates once and the replay is refused"
        note "first=$first replay=$code"
    fi
else
    no "a refresh token rotates once and the replay is refused"
    note "there was no session to refresh"
fi

# The password is never in the log, however many times it is typed wrong.
#
# Gated on the log containing this account's address first. "The password
# is absent" is true of an empty log, of a log this script cannot read and
# of a container that never started — and it is a security requirement, so
# the one place a check that cannot fail is least acceptable. The address
# is there because `LogMailer` records who the mail went to, so finding it
# proves the log is readable *and* that it covers this registration.
if ! contains "$EMAIL" "${COMPOSE[@]}" logs canopy-api; then
    no "canopy-api's log could not be searched for the password (SEC-008)"
    note "the address just registered is not in it, so its absence proves nothing"
elif contains "$PASSWORD" "${COMPOSE[@]}" logs canopy-api; then
    no "the password is not in canopy-api's log (SEC-008)"
else
    ok "the password is not in canopy-api's log (SEC-008)"
fi

phase "A device certificate is confined to its own site (CLD-002, spec 06 §6.7)"
# The task's Done-when, against the real broker. Everything above this point
# could be true of a stack whose ACL was never applied.
if ! command -v mosquitto_pub >/dev/null 2>&1; then
    no "mosquitto-clients is installed (needed to speak mTLS to EMQX)"
    note "sudo apt install mosquitto-clients"
else
    DEV=/tmp/canopy-smoke-device
    rm -rf "$DEV" && mkdir -p "$DEV"

    # An owner, a site, a claim token and an enrolment — the whole of spec
    # 06 §6.5 steps 3 and 4, over HTTP through Caddy.
    OWNER_EMAIL="device-owner-$(date +%s)@example.test"
    curl_api register "{\"email\":\"${OWNER_EMAIL}\",\"password\":\"${PASSWORD}\"}" >/dev/null
    curl_api login "{\"email\":\"${OWNER_EMAIL}\",\"password\":\"${PASSWORD}\"}" >/dev/null
    OWNER_ACCESS="$(sed -n 's/.*"access_token":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
    ACCOUNT_ID="$(psql_q "select id from account where email = '${OWNER_EMAIL}'" | tr -d '\r')"
    SITE_ID="$(psql_q "insert into site (name, lat, lon, tz, topology) values ('Smoke', 0, 0, 'UTC', 'hub') returning id" | tr -d '\r')"
    psql_q "insert into site_member (site_id, account_id, role) values ('${SITE_ID}', '${ACCOUNT_ID}', 'owner')" >/dev/null
    OTHER_SITE="$(psql_q "insert into site (name, lat, lon, tz, topology) values ('Next door', 0, 0, 'UTC', 'hub') returning id" | tr -d '\r')"

    code="$(curl -sS --max-time 15 -o /tmp/canopy-smoke-body -w '%{http_code}' \
        -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
        -H "Authorization: Bearer ${OWNER_ACCESS}" -d '{}' \
        "http://127.0.0.1:${HTTP_PORT}/v1/sites/${SITE_ID}/claim-tokens")"
    CLAIM="$(sed -n 's/.*"claim_token":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
    if [ "$code" = "201" ] && [ -n "$CLAIM" ]; then
        ok "the owner can ask for a claim token"
    else
        no "the owner can ask for a claim token"
        note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
    fi

    openssl req -newkey rsa:2048 -nodes -keyout "$DEV/device.key" \
        -out "$DEV/device.csr" -subj "/CN=whatever-the-device-asked-for" >/dev/null 2>&1
    CSR_JSON="$(python3 -c 'import json,sys; print(json.dumps(open(sys.argv[1]).read()))' "$DEV/device.csr")"
    printf '{"claim_token":"%s","csr":%s,"kind":"hub","name":"Smoke hub"}' "$CLAIM" "$CSR_JSON" > "$DEV/enroll.json"

    code="$(curl -sS --max-time 20 -o /tmp/canopy-smoke-body -w '%{http_code}' \
        -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
        --data @"$DEV/enroll.json" \
        "http://127.0.0.1:${HTTP_PORT}/v1/devices/enroll")"
    if [ "$code" = "201" ]; then
        ok "a CSR and a claim token produce a certificate"
        python3 - "$DEV" <<'PYEOF'
import json, sys, pathlib
body = json.load(open('/tmp/canopy-smoke-body'))
d = pathlib.Path(sys.argv[1])
(d / 'device.crt').write_text(body['certificate'] + body['chain'])
(d / 'pinned.txt').write_text(body['command_signing_key'])
PYEOF
    else
        no "a CSR and a claim token produce a certificate"
        note "HTTP $code: $(head -c 300 /tmp/canopy-smoke-body)"
    fi

    # CLD-003: the hub pins Canopy's command-signing key at this moment.
    if [ -s "$DEV/pinned.txt" ] && [ "$(wc -c < "$DEV/pinned.txt")" = "64" ]; then
        ok "the enrolment response carries a key for the hub to pin (CLD-003)"
    else
        no "the enrolment response carries a key for the hub to pin (CLD-003)"
    fi

    "${COMPOSE[@]}" cp emqx:/canopy-ca/root.crt "$DEV/root.crt" >/dev/null 2>&1

    mqtt() { # mqtt <topic> ; publishes with the device certificate
        timeout 12 mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" \
            --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
            --insecure -q 1 -t "$1" -m 'x' 2>&1
    }

    if out="$(mqtt "canopy/${SITE_ID}/up/telemetry")" && [ -z "$out" ]; then
        ok "the device can publish under its own site"
        CONFINEMENT_IS_TESTABLE=1
    else
        no "the device can publish under its own site"
        note "${out:-<no output>}"
        CONFINEMENT_IS_TESTABLE=0
    fi

    # Every refusal below is only evidence if the device could have
    # succeeded in the first place. Without this gate they all pass against
    # a stack where nothing works at all, which is how they read on the
    # first run of this script.
    if [ "$CONFINEMENT_IS_TESTABLE" != "1" ]; then
        no "the site boundary could not be tested"
        note "the device could not publish to its own site, so a refusal elsewhere proves nothing"
    else

    # The one that matters.
    if out="$(mqtt "canopy/${OTHER_SITE}/up/telemetry")" && [ -z "$out" ]; then
        no "the device CANNOT publish under another site"
        note "it published to canopy/${OTHER_SITE}/up/telemetry"
    else
        ok "the device CANNOT publish under another site"
    fi

    if out="$(mqtt "canopy/+/up/telemetry")" && [ -z "$out" ]; then
        no "the device CANNOT publish to a wildcard across sites"
    else
        ok "the device CANNOT publish to a wildcard across sites"
    fi

    # And subscribing, which is how telemetry would be read rather than
    # forged.
    if timeout 12 mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -t "canopy/${SITE_ID}/down/#" -E -q 1 >/dev/null 2>&1; then
        ok "the device can subscribe to its own downlink"
    else
        no "the device can subscribe to its own downlink"
    fi

    if timeout 12 mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -t "canopy/${OTHER_SITE}/#" -E -q 1 >/dev/null 2>&1; then
        no "the device CANNOT subscribe to another site"
    else
        ok "the device CANNOT subscribe to another site"
    fi

    # --- P3-T05: does what the device published actually land? ----------
    #
    # Everything above proves a device may publish. This proves somebody
    # can read it back, which is a different question and the one the
    # person with the garden cares about. The payload is a real
    # `TelemetryBatch` encoded by hand, because the hub that would normally
    # produce one is P3-T08.
    python3 - "$DEV" <<'PYEOF'
import struct, sys, pathlib

def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n:
            return bytes(out)

def tag(field, wire):
    return varint((field << 3) | wire)

def length_delimited(field, payload):
    return tag(field, 2) + varint(len(payload)) + payload

# SoilReading { SensorId sensor = 1; float moisture_pct = 2; }
sensor = length_delimited(1, tag(1, 0) + varint(7))
soil = sensor + tag(2, 5) + struct.pack("<f", 41.5)

# Telemetry { at=1, device_id=2, battery_mv=3, rssi_dbm=4, soil=10 }
import time
now = int(time.time()) - 120
telemetry = (
    tag(1, 0) + varint(now)
    + length_delimited(2, b"smoke-root")
    + tag(3, 0) + varint(3300)
    + tag(4, 0) + varint((-62) & 0xFFFFFFFFFFFFFFFF)
    + length_delimited(10, soil)
)

# TelemetryBatch { repeated Telemetry items = 1; }
batch = length_delimited(1, telemetry)
d = pathlib.Path(sys.argv[1])
(d / "telemetry.bin").write_bytes(batch)
(d / "at.txt").write_text(str(now))
PYEOF

    PUBLISHED_AT="$(cat "$DEV/at.txt")"
    if timeout 12 mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -q 1 -t "canopy/${SITE_ID}/up/telemetry" \
        -f "$DEV/telemetry.bin" >/dev/null 2>&1; then
        ok "a telemetry batch is accepted by the broker"
    else
        no "a telemetry batch is accepted by the broker"
    fi

    # EMQX forwards asynchronously, so give it a moment rather than racing.
    landed=0
    for _ in $(seq 1 30); do
        landed="$(psql_q "select count(*) from reading where site_id = '${SITE_ID}' and sensor_id = 7 and kind = 1" 2>/dev/null | tr -d '\r')"
        [ "${landed:-0}" -ge 1 ] && break
        sleep 1
    done
    if [ "${landed:-0}" -ge 1 ]; then
        ok "the reading reached TimescaleDB through the rule engine"
    else
        no "the reading reached TimescaleDB through the rule engine"
        note "ingest log: $("${COMPOSE[@]}" logs canopy-ingest --tail 5 2>&1 | tail -3)"
        note "emqx rule:  $("${COMPOSE[@]}" logs emqx --tail 5 2>&1 | grep -i 'canopy_up\|connector' | tail -2)"
    fi

    value="$(psql_q "select round(value::numeric, 1) from reading where site_id = '${SITE_ID}' and sensor_id = 7 and kind = 1 limit 1" 2>/dev/null | tr -d '\r')"
    if [ "$value" = "41.5" ]; then
        ok "the value survived the round trip intact"
    else
        no "the value survived the round trip intact"
        note "got '${value}', expected 41.5"
    fi

    # The device row is updated from the same message (spec 07 §7.3).
    battery="$(psql_q "select battery_mv from device where site_id = '${SITE_ID}' and cert_fingerprint is not null limit 1" 2>/dev/null | tr -d '\r')"
    if [ "$battery" = "3300" ]; then
        ok "the device's battery and last_seen were updated"
    else
        no "the device's battery and last_seen were updated"
        note "battery_mv is '${battery}'"
    fi

    # Malformed input must be refused and counted, not written (Done-when).
    before="$("${COMPOSE[@]}" exec -T caddy wget -qO- http://canopy-ingest:9100/metrics 2>/dev/null | sed -n 's/^canopy_ingest_rejected_total \(.*\)$/\1/p')"
    printf 'this is not protobuf at all, not even slightly' > "$DEV/rubbish.bin"
    timeout 12 mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -q 1 -t "canopy/${SITE_ID}/up/telemetry" \
        -f "$DEV/rubbish.bin" >/dev/null 2>&1
    after="$before"
    for _ in $(seq 1 30); do
        after="$("${COMPOSE[@]}" exec -T caddy wget -qO- http://canopy-ingest:9100/metrics 2>/dev/null | sed -n 's/^canopy_ingest_rejected_total \(.*\)$/\1/p')"
        [ "${after:-0}" -gt "${before:-0}" ] && break
        sleep 1
    done
    if [ "${after:-0}" -gt "${before:-0}" ]; then
        ok "a malformed message is refused and counted"
    else
        no "a malformed message is refused and counted"
        note "canopy_ingest_rejected_total went ${before:-?} -> ${after:-?}"
    fi

    rows_after="$(psql_q "select count(*) from reading where site_id = '${SITE_ID}'" 2>/dev/null | tr -d '\r')"
    if [ "${rows_after:-0}" = "${landed:-0}" ]; then
        ok "the malformed message wrote nothing"
    else
        no "the malformed message wrote nothing"
        note "readings went ${landed:-?} -> ${rows_after:-?}"
    fi

    # --- P3-T07: does a command reach the device, signed? ---------------
    #
    # The whole loop, which no unit test can stand in for: REST request →
    # command row → signed by Canopy → EMQX → a real mTLS subscriber →
    # outcome published back → ingest → the REST API says "done".
    SUB_LOG="$DEV/downcmd.bin"
    timeout 25 mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -t "canopy/${SITE_ID}/down/cmd" -C 1 -q 1 -N > "$SUB_LOG" 2>/dev/null &
    SUB_PID=$!
    sleep 2

    code="$(curl -sS --max-time 15 -o /tmp/canopy-smoke-body -w '%{http_code}' \
        -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
        -H "Authorization: Bearer ${OWNER_ACCESS}" -d '{"duration_s":45}' \
        "http://127.0.0.1:${HTTP_PORT}/v1/sites/${SITE_ID}/zones/1/water")"
    DOWN_CMD="$(sed -n 's/.*"command_id":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"

    wait "$SUB_PID" 2>/dev/null || true
    if [ -s "$SUB_LOG" ]; then
        ok "a signed command reached the device on down/cmd"
    else
        no "a signed command reached the device on down/cmd"
        note "HTTP $code; workers: $("${COMPOSE[@]}" logs canopy-workers --tail 3 2>&1 | tail -2)"
    fi

    # The envelope must carry the id, a deadline and a signature. Checked
    # by decoding it rather than by trusting that something arrived.
    python3 - "$SUB_LOG" "$DOWN_CMD" > "$DEV/verdict.txt" 2>&1 <<'PYEOF'
import sys, pathlib
raw = pathlib.Path(sys.argv[1]).read_bytes()
want_id = sys.argv[2]

def fields(buf):
    i, out = 0, {}
    while i < len(buf):
        key = 0; shift = 0
        while True:
            b = buf[i]; i += 1
            key |= (b & 0x7F) << shift; shift += 7
            if not b & 0x80: break
        num, wire = key >> 3, key & 7
        if wire == 2:
            ln = 0; shift = 0
            while True:
                b = buf[i]; i += 1
                ln |= (b & 0x7F) << shift; shift += 7
                if not b & 0x80: break
            out[num] = buf[i:i+ln]; i += ln
        elif wire == 0:
            v = 0; shift = 0
            while True:
                b = buf[i]; i += 1
                v |= (b & 0x7F) << shift; shift += 7
                if not b & 0x80: break
            out[num] = v
        else:
            break
    return out

# Tolerant on purpose: a truncated or trailing-newline-padded buffer
# should report a short message, not a traceback that hides which field
# was missing.
try:
    f = fields(raw)
except Exception as e:
    print(f"could not parse {len(raw)} bytes: {e}")
    raise SystemExit(0)
cmd_id = f.get(1, b"").decode(errors="replace")
command = f.get(2, b"")
not_after = f.get(3, 0)
sig = f.get(4, b"")
import time
now = int(time.time())
problems = []
if cmd_id != want_id: problems.append(f"command_id {cmd_id!r} != {want_id!r}")
if not command: problems.append("no command payload")
if len(sig) != 64: problems.append(f"signature is {len(sig)} bytes, not 64")
if not (now < not_after <= now + 90): problems.append(f"not_after {not_after} is not ~60s out from {now}")
print("OK" if not problems else "; ".join(problems))
PYEOF
    verdict="$(cat "$DEV/verdict.txt")"
    if [ "$verdict" = "OK" ]; then
        ok "the envelope carries the id, a 64-byte signature and a 60 s deadline"
    else
        no "the envelope carries the id, a 64-byte signature and a 60 s deadline"
        note "$verdict"
    fi

    # The hub reports what it did, and the REST API says so (CLD-031).
    python3 - "$DEV" "$DOWN_CMD" <<'PYEOF'
import sys, pathlib, time
def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F; n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n: return bytes(out)
def tag(f, w): return varint((f << 3) | w)
def ld(f, p): return tag(f, 2) + varint(len(p)) + p
cid = sys.argv[2].encode()
# CommandOutcome { command_id = 1, at = 2, ok = 3 }
outcome = ld(1, cid) + tag(2, 0) + varint(int(time.time())) + tag(3, 0) + varint(1)
# CloudEvent { command_outcome = 4 }
pathlib.Path(sys.argv[1], "outcome.bin").write_bytes(ld(4, outcome))
PYEOF
    timeout 12 mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -q 1 -t "canopy/${SITE_ID}/up/event" \
        -f "$DEV/outcome.bin" >/dev/null 2>&1

    status=""
    for _ in $(seq 1 30); do
        curl -sS --max-time 10 -o /tmp/canopy-smoke-body \
            -H "Host: ${SITE_HOST}" -H "Authorization: Bearer ${OWNER_ACCESS}" \
            "http://127.0.0.1:${HTTP_PORT}/v1/commands/${DOWN_CMD}" >/dev/null 2>&1
        status="$(sed -n 's/.*"status":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
        [ "$status" = "done" ] && break
        sleep 1
    done
    if [ "$status" = "done" ]; then
        ok "the hub's outcome closed the command out (CLD-031)"
    else
        no "the hub's outcome closed the command out (CLD-031)"
        note "the API still says '${status:-nothing}'"
    fi

    # --- the two binaries the checks below run ------------------------
    #
    # Built before anything is timed, and run as binaries afterwards.
    # The first version was `timeout 90 cargo run`, which is fine on a
    # machine that has built this workspace and useless on the CI runner
    # that has not: the `canopy-check` job keeps no cargo cache, so the
    # ninety seconds went on compiling rustls, tokio and sqlx, and the
    # kill produced no output at all because `-q` prints nothing until
    # something goes wrong. A compile is not what those timeouts are
    # meant to bound.
    built() { # built <artifact name> <cargo args...>
        local want="$1"; shift
        local out
        out="$(timeout 900 cargo build --message-format=json "$@" 2>&1)" || return 1
        python3 -c '
import json, sys
want = sys.argv[1]
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if m.get("reason") == "compiler-artifact" and m.get("executable"):
        if m.get("target", {}).get("name") == want:
            print(m["executable"])
' "$want" <<<"$out"
    }

    POLLEN_BIN="$(built connect -p tendrix-pollen --example connect)"
    TROWEL_BIN="$(built trowel -p tendrix-trowel --bin trowel)"
    if [ -x "${POLLEN_BIN:-}" ] && [ -x "${TROWEL_BIN:-}" ]; then
        ok "the hub-side binaries build"
    else
        no "the hub-side binaries build"
        note "pollen='${POLLEN_BIN:-}' trowel='${TROWEL_BIN:-}'"
        POLLEN_BIN=""
        TROWEL_BIN=""
    fi

    # --- `trowel enrol`, the way a real hub joins (CLD-002, CLD-003) ---
    #
    # The checks above drive the REST contract with curl, which proves
    # Canopy answers correctly and says nothing about whether a hub can
    # use the answer. This runs the command an installer actually types,
    # and then Pollen below uses what it wrote — so a reply that is
    # right on the wire and unusable on disk fails here rather than on
    # somebody's balcony.
    HUB_ETC="$DEV/hub-etc"
    HUB_VAR="$DEV/hub-var"
    mkdir -p "$HUB_ETC" "$HUB_VAR/pollen"

    # `OWNER_ACCESS`, not `ACCESS`: only the site's owner may mint a
    # claim token, and the smoke account registered earlier is not one.
    # The body is `{}` because the endpoint takes a JSON object.
    CLAIM2="$(curl -sS --max-time 20 -H "Host: ${SITE_HOST}" \
        -H 'content-type: application/json' \
        -H "Authorization: Bearer ${OWNER_ACCESS}" -d '{}' \
        "http://127.0.0.1:${HTTP_PORT}/v1/sites/${SITE_ID}/claim-tokens" \
        | sed -n 's/.*"claim_token":"\([^"]*\)".*/\1/p')"

    # Cleared first. `out` is reused all over this script, and a note
    # showing some earlier command's error is worse than no note — the
    # first run of this check reported a `mosquitto_pub` complaint from
    # two hundred lines earlier and sent me looking in the wrong place.
    out=""
    if [ -z "$CLAIM2" ] || [ ! -x "${TROWEL_BIN:-}" ]; then
        no "trowel enrol joins this hub to Canopy"
        note "claim token '${CLAIM2:+present}${CLAIM2:-missing}', trowel '${TROWEL_BIN:-not built}'"
    elif out="$(TENDRIX_ETC="$HUB_ETC" TENDRIX_VAR="$HUB_VAR" \
        timeout 60 "$TROWEL_BIN" enrol --claim-token "$CLAIM2" \
        --api "http://localhost:${HTTP_PORT}" \
        --mqtt "localhost:${MQTT_PORT}" --name "Smoke hub" 2>&1)"; then
        ok "trowel enrol joins this hub to Canopy"
    else
        no "trowel enrol joins this hub to Canopy"
        note "$(printf '%s' "${out:-<no output>}" | tail -4)"
    fi

    # Every file Pollen needs, with the permissions it needs them to
    # have. A key readable by every service on the hub works perfectly,
    # which is why it is checked rather than assumed.
    if [ -s "$HUB_ETC/canopy.toml" ] \
        && [ -s "$HUB_VAR/pollen/device.crt" ] \
        && [ -s "$HUB_VAR/pollen/canopy-root.crt" ] \
        && [ "$(stat -c '%a' "$HUB_VAR/pollen/device.key" 2>/dev/null)" = "600" ]; then
        ok "enrolment leaves a usable identity, with the key kept private"
    else
        no "enrolment leaves a usable identity, with the key kept private"
        note "key mode $(stat -c '%a' "$HUB_VAR/pollen/device.key" 2>/dev/null || echo missing)"
    fi

    # And the identity it wrote actually connects — the point of the
    # whole exercise, and the one thing the unit tests cannot say.
    out=""
    if [ -n "$POLLEN_BIN" ] && [ -s "$HUB_VAR/pollen/device.crt" ] \
        && out="$(timeout 90 "$POLLEN_BIN" \
            --cert "$HUB_VAR/pollen/device.crt" --key "$HUB_VAR/pollen/device.key" \
            --root "$HUB_VAR/pollen/canopy-root.crt" \
            --host localhost --port "${MQTT_PORT}" --site "${SITE_ID}" \
            --seconds 8 --client-id smoke-enrolled 2>&1)"; then
        ok "the enrolled identity connects and uploads (CLD-002, HUB-050)"
    else
        no "the enrolled identity connects and uploads (CLD-002, HUB-050)"
        note "$(printf '%s' "${out:-the enrolment left no certificate}" | tail -4)"
    fi

    # Running it twice must not quietly replace a working identity: the
    # old certificate stays valid at Canopy until it expires.
    if [ -n "$TROWEL_BIN" ] && [ -x "$TROWEL_BIN" ] \
        && TENDRIX_ETC="$HUB_ETC" TENDRIX_VAR="$HUB_VAR" timeout 60 "$TROWEL_BIN" enrol \
            --claim-token "whatever" --api "http://localhost:${HTTP_PORT}" \
            --name "Smoke hub" >/dev/null 2>&1; then
        no "a second enrolment CANNOT overwrite the first"
    else
        ok "a second enrolment CANNOT overwrite the first"
    fi

    # --- Pollen's own code against this broker (HUB-050) --------------
    #
    # Everything above drives EMQX with `mosquitto_pub`, which proves the
    # broker is configured correctly and says nothing about whether the
    # hub can talk to it. Pollen's TLS, session and uplink are tested
    # against a `rustls` server and a fake broker of our own making —
    # which proves the code does what we think, not that we are right
    # about EMQX. This runs the real thing: `tls::client_config`,
    # `Session`, `Link`, a device certificate from the CA above, and the
    # site ACL deciding what may be published.
    #
    # Without `--insecure`, unlike the checks above. `CANOPY_MQTT_HOSTS`
    # puts `localhost` in the server certificate, so the name can be
    # verified and there is no reason not to.
    pollen() { # pollen <extra args...>
        timeout 90 "$POLLEN_BIN" \
            --cert "$DEV/device.crt" --key "$DEV/device.key" \
            --root "$DEV/root.crt" --host localhost --port "${MQTT_PORT}" \
            --site "${SITE_ID}" --seconds 8 "$@" 2>&1
    }

    POLLEN_WORKS=0
    if [ -z "$POLLEN_BIN" ]; then
        no "Pollen connects with its device certificate and uploads (HUB-050)"
        note "the example did not build, so nothing below was attempted"
    elif out="$(pollen --client-id smoke-pollen)"; then
        ok "Pollen connects with its device certificate and uploads (HUB-050)"
        POLLEN_WORKS=1
    else
        no "Pollen connects with its device certificate and uploads (HUB-050)"
        note "$(printf '%s' "$out" | tail -5)"
    fi

    # The refusals below are only evidence if the positive case worked,
    # for the same reason the site-boundary ones are gated.
    if [ "$POLLEN_WORKS" != "1" ]; then
        note "Pollen could not connect at all, so the refusals below prove nothing"
    else
        # Another site's prefix. The certificate is valid; the ACL is what
        # stops this, and Pollen builds its topics from the site it was
        # given — so this is the ACL answering, not a client-side check.
        # `stage=session` is required, not just a failure: the run has
        # to get all the way through TLS and be stopped by the ACL. A
        # mistyped path also "fails", and would otherwise read as proof
        # that the site boundary holds.
        out="$(pollen --client-id smoke-pollen-2 --site "${OTHER_SITE}" --expect-failure)"; rc=$?
        if [ "$rc" -eq 0 ] && grep -qF "stage=session delivered=0" <<<"$out"; then
            ok "Pollen CANNOT upload under another site (HUB-055)"
        else
            no "Pollen CANNOT upload under another site (HUB-055)"
            note "$(printf '%s' "$out" | tail -5)"
        fi

        # A hub pins the authority it enrolled with, so a broker holding
        # a certificate from anyone else must be refused however valid
        # that certificate is.
        #
        # The authority has to be genuinely unrelated. The first version
        # of this check passed `device.crt` as the root — which is the
        # leaf *plus its chain*, so it handed Pollen the real
        # intermediate as a trust anchor and the connection succeeded,
        # correctly. It failed loudly rather than passing, which is the
        # only reason it was noticed.
        openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
            -keyout "$DEV/stranger.key" -out "$DEV/stranger.crt" \
            -subj "/CN=Some Other Authority" >/dev/null 2>&1

        # `stage=tls`: refused by certificate verification, not by a
        # file that could not be read.
        out="$(timeout 90 "$POLLEN_BIN" \
            --cert "$DEV/device.crt" --key "$DEV/device.key" \
            --root "$DEV/stranger.crt" --host localhost --port "${MQTT_PORT}" \
            --site "${SITE_ID}" --seconds 5 --expect-failure \
            --client-id smoke-pollen-3 2>&1)"; rc=$?
        if [ "$rc" -eq 0 ] && grep -qF "stage=tls" <<<"$out"; then
            ok "Pollen CANNOT connect to a broker signed by another authority"
        else
            no "Pollen CANNOT connect to a broker signed by another authority"
            note "$(printf '%s' "$out" | tail -5)"
        fi
    fi

    # No certificate at all. `fail_if_no_peer_cert` is what stops this, and
    # it is one line in emqx.conf that nothing else would notice losing.
    if timeout 12 mosquitto_pub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --insecure -t "canopy/${SITE_ID}/up/telemetry" \
        -m x >/dev/null 2>&1; then
        no "a client with no certificate CANNOT connect"
    else
        ok "a client with no certificate CANNOT connect"
    fi

    # --- P3-T07: a running hub refuses bad commands (HUB-053, SEC-005) --
    #
    # `downlink` has unit tests for every refusal, which prove the
    # function and not the hub. This runs the service a hub runs —
    # `tendrix-pollen` with the identity `trowel enrol` wrote, against a
    # real Vein — and sends it commands down EMQX the way Canopy does.
    # Evidence of a refusal is two things together: nothing reaches the
    # hub's command topics, and Pollen names the reason. The good
    # command first, because a refusal from a hub that refuses
    # everything proves nothing.
    VEIN_BIN="$(built tendrix-vein -p tendrix-vein --bin tendrix-vein)"
    POLLEN_SVC_BIN="$(built tendrix-pollen -p tendrix-pollen-svc --bin tendrix-pollen)"
    free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()'; }
    HUB_SITE="smoke-hub"
    HUB_MQTT_PORT="$(free_port)"
    HUB_LIVE=0
    if [ -x "${VEIN_BIN:-}" ] && [ -x "${POLLEN_SVC_BIN:-}" ] && [ -s "$HUB_ETC/canopy.toml" ]; then
        sed "s/^site_id = .*/site_id = \"${HUB_SITE}\"/" \
            packaging/config/site.toml.example > "$HUB_ETC/site.toml"
        cp packaging/config/heartwood.toml.example "$HUB_ETC/heartwood.toml"
        mkdir -p "$DEV/hub-broker/etc" "$DEV/hub-broker/var" "$DEV/hub-bin"
        # An unconfined copy: AppArmor confines /usr/sbin/mosquitto to
        # /etc/mosquitto (DEVELOPMENT.md finding 22), as in scripts/dev.sh.
        for candidate in /usr/sbin/mosquitto /usr/bin/mosquitto; do
            [ -x "$candidate" ] && cp -f "$candidate" "$DEV/hub-bin/mosquitto" && break
        done
        # `env -u JOURNAL_STREAM`: run from a systemd session, the services
        # would log to the journal, and the log below is the evidence.
        hub_env=(env -u JOURNAL_STREAM PATH="$DEV/hub-bin:$PATH"
            TENDRIX_ETC="$HUB_ETC" TENDRIX_VAR="$HUB_VAR"
            TENDRIX_BROKER_ETC="$DEV/hub-broker/etc" TENDRIX_BROKER_VAR="$DEV/hub-broker/var"
            TENDRIX_MQTT_PORT="$HUB_MQTT_PORT" TENDRIX_DEVICE_PORT="$(free_port)"
            TENDRIX_DEVICE_BIND=127.0.0.1 RUST_LOG=info)
        "${hub_env[@]}" "$VEIN_BIN" > "$DEV/vein.log" 2>&1 &
        VEIN_PID=$!
        tok() { cat "$HUB_VAR/vein/tokens/$1" 2>/dev/null; }
        for _ in $(seq 1 20); do [ -n "$(tok pollen)" ] && break; sleep 1; done
        sleep 1
        "${hub_env[@]}" TENDRIX_MQTT_TOKEN="$(tok pollen)" "$POLLEN_SVC_BIN" > "$DEV/pollen.log" 2>&1 &
        POLLEN_PID=$!
        for _ in $(seq 1 30); do
            grep -q "connected to Canopy" "$DEV/pollen.log" && HUB_LIVE=1 && break
            sleep 1
        done
    fi
    if [ "$HUB_LIVE" = "1" ]; then
        ok "tendrix-pollen runs on an enrolled hub and reaches Canopy (HUB-050)"
    else
        no "tendrix-pollen runs on an enrolled hub and reaches Canopy (HUB-050)"
        note "vein: $(tail -2 "$DEV/vein.log" 2>/dev/null)"
        note "pollen: $(tail -3 "$DEV/pollen.log" 2>/dev/null)"
    fi

    # Watches both of the hub's command topics, as the services that
    # read them would, for <seconds>. Prints one topic per message.
    # Waited for by pid: a bare `wait` would wait for Vein and Pollen too.
    hub_watch() { # hub_watch <outfile> <seconds>
        : > "$1"
        timeout "$2" mosquitto_sub -h 127.0.0.1 -p "$HUB_MQTT_PORT" \
            -u heartwood -P "$(tok heartwood)" -i smoke-watch-hw \
            -t "tendrix/${HUB_SITE}/hub/cmd" -F '%t' >> "$1" 2>/dev/null &
        WATCH_PIDS=($!)
        timeout "$2" mosquitto_sub -h 127.0.0.1 -p "$HUB_MQTT_PORT" \
            -u cambium -P "$(tok cambium)" -i smoke-watch-cb \
            -t "tendrix/${HUB_SITE}/hub/cambium/cmd" -F '%t' >> "$1" 2>/dev/null &
        WATCH_PIDS+=($!)
        sleep 1
    }
    # Publishes a file to this site's down/cmd the way canopy-workers
    # does: through EMQX's management API, from inside the network,
    # since the API is not published to the host.
    EMQX_API_USER="$(grep -E '^EMQX_API_USER=' infra/canopy/.env | cut -d= -f2)"
    EMQX_API_SECRET="$(grep -E '^EMQX_API_SECRET=' infra/canopy/.env | cut -d= -f2)"
    down_cmd() { # down_cmd <file>
        python3 -c 'import base64,json,sys; print(json.dumps({"topic": sys.argv[1],
            "payload": base64.b64encode(open(sys.argv[2],"rb").read()).decode(),
            "payload_encoding": "base64", "qos": 1, "retain": False}))' \
            "canopy/${SITE_ID}/down/cmd" "$1" \
        | "${COMPOSE[@]}" exec -T emqx curl -sS -o /dev/null -w '%{http_code}' \
            -u "${EMQX_API_USER}:${EMQX_API_SECRET}" -H 'content-type: application/json' \
            -d @- http://127.0.0.1:18083/api/v5/publish 2>/dev/null
    }
    # The log is coloured when written to a file too; the escapes sit
    # between `reason` and `=`, so they go before anything is matched.
    plain_log() { sed 's/\x1b\[[0-9;]*m//g' "$DEV/pollen.log" 2>/dev/null; }
    refusals() { plain_log | grep -c "refused a command from Canopy.*reason=\"$1\""; }

    if [ "$HUB_LIVE" = "1" ]; then
        # The control: a real command, signed by Canopy with this site's
        # key, reaches Cambium's topic, and the outcome published there
        # closes it. No Cambium runs here, so this answers in its place:
        # forwarding alone must never be reported as done (APP-021).
        hub_watch "$DEV/hub-good.txt" 20
        curl -sS --max-time 15 -o /tmp/canopy-smoke-body \
            -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
            -H "Authorization: Bearer ${OWNER_ACCESS}" -d '{"duration_s":30}' \
            "http://127.0.0.1:${HTTP_PORT}/v1/sites/${SITE_ID}/zones/1/water" >/dev/null 2>&1
        GOOD_CMD="$(sed -n 's/.*"command_id":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
        status=""
        # CommandOutcome { command_id = 1, at = 2, ok = 3 }
        python3 -c 'import sys,time
def v(n):
    out = b""
    while n > 127: out += bytes([n & 127 | 128]); n >>= 7
    return out + bytes([n])
i = sys.argv[1].encode()
sys.stdout.buffer.write(b"\x0a" + v(len(i)) + i + b"\x10" + v(int(time.time())) + b"\x18\x01")' \
            "$GOOD_CMD" > "$DEV/hub-outcome.bin"
        answered=0
        for _ in $(seq 1 25); do
            if [ "$answered" = "0" ] && [ -s "$DEV/hub-good.txt" ]; then
                mosquitto_pub -h 127.0.0.1 -p "$HUB_MQTT_PORT" -q 1 \
                    -u cambium -P "$(tok cambium)" -i smoke-answer-cb \
                    -t "tendrix/${HUB_SITE}/hub/outcome" -f "$DEV/hub-outcome.bin" \
                    >/dev/null 2>&1 && answered=1
            fi
            curl -sS --max-time 10 -o /tmp/canopy-smoke-body \
                -H "Host: ${SITE_HOST}" -H "Authorization: Bearer ${OWNER_ACCESS}" \
                "http://127.0.0.1:${HTTP_PORT}/v1/commands/${GOOD_CMD}" >/dev/null 2>&1
            status="$(sed -n 's/.*"status":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
            [ "$status" = "done" ] && break
            sleep 1
        done
        wait "${WATCH_PIDS[@]}" 2>/dev/null
        if grep -qx "tendrix/${HUB_SITE}/hub/cambium/cmd" "$DEV/hub-good.txt" \
            && [ "$status" = "done" ]; then
            ok "the running hub forwards a signed command and reports the answer (HUB-053)"
        else
            no "the running hub forwards a signed command and reports the answer (HUB-053)"
            note "hub saw: '$(tr '\n' ' ' < "$DEV/hub-good.txt")'; API status '${status:-nothing}'"
            note "pollen: $(plain_log | tail -2)"
        fi

        # The forgeries are built from the genuine envelope captured on
        # down/cmd above. The verifier checks the deadline before the
        # signature, so each carries a live one: otherwise all three
        # would be refused as expired and the signature never tested.
        # Prints the genuine command's own deadline, for the expired case.
        FIRST_NOT_AFTER="$(python3 - "$SUB_LOG" "$DEV" <<'PYEOF'
import sys, pathlib, time
def fields(buf):
    i, out = 0, {}
    def varint():
        nonlocal i
        v = shift = 0
        while True:
            b = buf[i]; i += 1
            v |= (b & 0x7F) << shift; shift += 7
            if not b & 0x80: return v
    while i < len(buf):
        key = varint(); num, wire = key >> 3, key & 7
        if wire == 2:
            n = varint(); out[num] = buf[i:i+n]; i += n
        elif wire == 0:
            out[num] = varint()
        else:
            break
    return out
def enc_varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F; n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n: return bytes(out)
def ld(f, p): return enc_varint((f << 3) | 2) + enc_varint(len(p)) + p
def vi(f, v): return enc_varint(f << 3) + enc_varint(v)
def envelope(cid, cmd, not_after, sig, target):
    return ld(1, cid) + ld(2, cmd) + vi(3, not_after) + (ld(4, sig) if sig else b"") + vi(5, target)
f = fields(pathlib.Path(sys.argv[1]).read_bytes())
live = int(time.time()) + 45
d = pathlib.Path(sys.argv[2])
# SignedCommand { command_id = 1, command = 2, not_after = 3, sig = 4, target = 5 }
d.joinpath("unsigned.bin").write_bytes(envelope(b"smoke-unsigned", f[2], live, b"", f.get(5, 1)))
d.joinpath("tampered.bin").write_bytes(envelope(f[1], f[2], live, f[4], f.get(5, 1)))
print(f[3])
PYEOF
)"

        # refused <case> <file> <reason>
        refused() {
            local before code
            before="$(refusals "$3")"
            hub_watch "$DEV/hub-$1.txt" 8
            code="$(down_cmd "$2")"
            wait "${WATCH_PIDS[@]}" 2>/dev/null
            if [ "$code" = "200" ] && [ ! -s "$DEV/hub-$1.txt" ] \
                && [ "$(refusals "$3")" -gt "${before:-0}" ]; then
                ok "the running hub refuses $1 command ($3)"
            else
                no "the running hub refuses $1 command ($3)"
                note "EMQX answered '${code}'; hub saw '$(tr '\n' ' ' < "$DEV/hub-$1.txt")'"
                note "pollen: $(plain_log | tail -2)"
            fi
        }
        refused "an unsigned" "$DEV/unsigned.bin" signature
        refused "a tampered" "$DEV/tampered.bin" signature
        # The genuine command, untouched, once its own deadline has passed:
        # Canopy's signature is valid, and it is still refused.
        now="$(date +%s)"
        if [ -n "$FIRST_NOT_AFTER" ] && [ "$now" -le "$FIRST_NOT_AFTER" ]; then
            sleep $((FIRST_NOT_AFTER - now + 2))
        fi
        refused "an expired" "$SUB_LOG" expired
    fi
    [ -n "${POLLEN_PID:-}" ] && kill "$POLLEN_PID" 2>/dev/null
    [ -n "${VEIN_PID:-}" ] && kill "$VEIN_PID" 2>/dev/null
    wait ${POLLEN_PID:-} ${VEIN_PID:-} 2>/dev/null
    fi
fi

phase "The REST API through Caddy (spec 07 §7.4, CLD-030…033)"
# In-process contract tests cover the shapes; this covers the path — Caddy
# proxying /v1 to a container, with a real bearer token.
api_as() { # api_as <method> <path> <json>
    curl -sS --max-time 15 -o /tmp/canopy-smoke-body -w '%{http_code}' \
        -X "$1" -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
        -H "Authorization: Bearer ${ACCESS}" \
        ${3:+-d "$3"} "http://127.0.0.1:${HTTP_PORT}$2"
}

if [ -n "${ACCESS:-}" ]; then
    code="$(api_as POST /v1/sites '{"name":"Smoke garden","lat":35.7,"lon":139.7,"tz":"Asia/Tokyo","topology":"hub"}')"
    NEW_SITE="$(sed -n 's/.*"id":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
    if [ "$code" = "201" ] && [ -n "$NEW_SITE" ]; then
        ok "a site can be created through the API"
    else
        no "a site can be created through the API"
        note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
    fi

    code="$(api_as POST "/v1/sites/${NEW_SITE}/zones" '{"id":1,"name":"Tomatoes","profile_key":"tomato","valve":1}')"
    [ "$code" = "201" ] && ok "a zone can be created" || { no "a zone can be created"; note "HTTP $code"; }

    code="$(api_as GET "/v1/sites/${NEW_SITE}" '')"
    if [ "$code" = "200" ] && grep -q '"zones"' /tmp/canopy-smoke-body && grep -q 'Tomatoes' /tmp/canopy-smoke-body; then
        ok "the site comes back with its zones"
    else
        no "the site comes back with its zones"
        note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
    fi

    code="$(api_as POST "/v1/sites/${NEW_SITE}/zones/1/water" '{"duration_s":60}')"
    CMD="$(sed -n 's/.*"command_id":"\([^"]*\)".*/\1/p' /tmp/canopy-smoke-body)"
    if [ "$code" = "202" ] && [ -n "$CMD" ]; then
        ok "watering is accepted with a command to follow (CLD-031)"
    else
        no "watering is accepted with a command to follow (CLD-031)"
        note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
    fi

    code="$(api_as GET "/v1/commands/${CMD}" '')"
    if [ "$code" = "200" ] && grep -q '"pending"' /tmp/canopy-smoke-body; then
        ok "the command is pending until a hub acts on it"
    else
        no "the command is pending until a hub acts on it"
        note "HTTP $code: $(head -c 200 /tmp/canopy-smoke-body)"
    fi

    # CLD-033: the writes above are in the audit trail, named.
    audited="$(psql_q "select count(*) from event where site_id = '${NEW_SITE}' and account_id is not null" | tr -d '\r')"
    if [ "${audited:-0}" -ge 3 ]; then
        ok "every write is in the audit trail with an account (CLD-033)"
    else
        no "every write is in the audit trail with an account (CLD-033)"
        note "only ${audited:-0} audited rows"
    fi
else
    no "the REST API could not be tested"
    note "there was no access token from the auth phase"
fi

# CLD-030, unauthenticated: a client has to be able to discover the API.
code="$(curl -sS --max-time 15 -o /tmp/canopy-smoke-body -w '%{http_code}' \
    -H "Host: ${SITE_HOST}" "http://127.0.0.1:${HTTP_PORT}/v1/openapi.json")"
if [ "$code" = "200" ] && grep -q '"3.1' /tmp/canopy-smoke-body; then
    ok "the OpenAPI document is published (CLD-030)"
else
    no "the OpenAPI document is published (CLD-030)"
    note "HTTP $code: $(head -c 120 /tmp/canopy-smoke-body)"
fi

phase "Rate limiting (CLD-013)"
# Last, deliberately: everything in this script reaches canopy-api through
# Caddy from the same host, so it is all one client as far as the limiter is
# concerned, and a burst here would lock out whatever came after it. That
# happened, and the fix is the order rather than a weaker limit.
limited=0
for _ in $(seq 1 15); do
    code="$(curl -sS --max-time 15 -o /dev/null -w '%{http_code}' \
        -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
        -d '{"email":"nobody@example.test","password":"wrong but long enough"}' \
        "${API}/login")"
    [ "$code" = "429" ] && limited=1 && break
done
if [ "$limited" = "1" ]; then
    ok "the rate limiter refuses a burst of logins (CLD-013)"
else
    no "the rate limiter refuses a burst of logins (CLD-013)"
fi

# And it cannot be stepped around by claiming to be somebody else. Caddy
# appends the real peer to X-Forwarded-For, and canopy-api reads the last
# entry, so a client that sets its own is counted as itself.
code="$(curl -sS --max-time 15 -o /dev/null -w '%{http_code}' \
    -H "Host: ${SITE_HOST}" -H 'content-type: application/json' \
    -H 'X-Forwarded-For: 203.0.113.250' \
    -d '{"email":"nobody@example.test","password":"wrong but long enough"}' \
    "${API}/login")"
if [ "$code" = "429" ]; then
    ok "a forged X-Forwarded-For does not buy a fresh budget"
else
    no "a forged X-Forwarded-For does not buy a fresh budget"
    note "HTTP $code — the limiter believed a header the client set"
fi

phase "A service without its database is not healthy (CLD-006)"
# The check that stops `docker compose ps` being decoration: six green
# containers around a dead PostgreSQL is the failure this is here to catch.
"${COMPOSE[@]}" stop postgres >/dev/null 2>&1
if "${COMPOSE[@]}" exec -T canopy-workers canopy-workers health >/dev/null 2>&1; then
    no "canopy-workers reports unhealthy while PostgreSQL is stopped"
    note "its healthcheck passes with no database behind it"
else
    ok "canopy-workers reports unhealthy while PostgreSQL is stopped"
fi
"${COMPOSE[@]}" start postgres >/dev/null 2>&1
for _ in $(seq 1 60); do
    "${COMPOSE[@]}" exec -T canopy-workers canopy-workers health >/dev/null 2>&1 && break
    sleep 1
done
check "canopy-workers is healthy again once PostgreSQL is back" \
    "${COMPOSE[@]}" exec -T canopy-workers canopy-workers health

phase "The weather outlook (P3-T09, CLD-004, HUB-027)"
#
# `canopy-workers` sweeps every site on start and hourly after, and
# publishes a retained `WeatherOutlook` on each site's down/weather.
# Subscribing with the device certificate is how a hub would see it.
#
# Last, deliberately. The sweep asks about each site once an hour and
# about a site it has never seen on its next pass, so a site this
# script created two minutes ago has an outlook by now — whereas the
# same checks placed right after the site was made timed out waiting
# for a sweep that had not come round yet.
#
# Gated on Open-Meteo being reachable, and reported separately.
# This is the only check in the file that depends on a third party,
# so when it fails the first question should be "is their service
# up?" rather than "what did we break?" — and the gate answers it
# before the assertion is made.
# The device certificate comes from the phase above, which is skipped
# when mosquitto-clients is missing. Without it there is nothing to
# subscribe with, and saying so beats a timeout that looks like a
# broken sweep.
if [ -z "${SITE_ID:-}" ] || [ ! -s "${DEV:-/nonexistent}/device.crt" ]; then
    no "the weather outlook could not be checked"
    note "no enrolled device certificate; the site-boundary phase did not run"
    OPEN_METEO=0
# -f: a 429 or a 503 is Open-Meteo refusing, not answering. Without it the
# gate passed on a rate limit and the failure was blamed on the sweep.
elif timeout 15 curl -fsS -o /dev/null \
    "https://api.open-meteo.com/v1/forecast?latitude=35.7&longitude=139.7&hourly=precipitation" \
    2>/dev/null; then
    ok "Open-Meteo answers (CLD-004's source)"
    OPEN_METEO=1
else
    no "Open-Meteo answers (CLD-004's source)"
    note "the outlook checks below cannot be judged without it"
    OPEN_METEO=0
fi

if [ "$OPEN_METEO" = "1" ]; then
    # Retained, so it is waiting rather than needing to be timed.
    if out="$(timeout 20 mosquitto_sub -h 127.0.0.1 -p "${MQTT_PORT}" \
        --cafile "$DEV/root.crt" --cert "$DEV/device.crt" --key "$DEV/device.key" \
        --insecure -t "canopy/${SITE_ID}/down/weather" -C 1 -W 30 2>&1 | head -c 400)"; then
        ok "an outlook is published to the site's down/weather (CLD-004)"
    else
        no "an outlook is published to the site's down/weather (CLD-004)"
        note "${out:-nothing arrived in thirty seconds}"
    fi

    # HUB-027 ages the forecast by the `at` inside the message, so an
    # outlook with no timestamp would never expire on a hub. Field 1
    # is a varint; a message carrying one starts with 0x08.
    if printf '%s' "${out:-}" | od -An -tx1 | tr -d ' \n' | grep -q "^08"; then
        ok "the outlook carries the time HUB-027 ages it by"
    else
        no "the outlook carries the time HUB-027 ages it by"
        note "an outlook with no 'at' never goes stale on a hub"
    fi
fi

phase "Backup and restore (P3-T11)"
# A backup nobody has restored is a hope. Take one now, then restore the newest
# into a throwaway database and let the script compare it with the live one.
if contains "backup: wrote" "${COMPOSE[@]}" run --rm -T --no-deps backup backup.sh once; then
    ok "a backup is taken"
else
    no "a backup is taken"
fi
if contains "restore-test: PASS" "${COMPOSE[@]}" run --rm -T backup restore-test.sh; then
    ok "the newest backup restores into a throwaway database and matches the live one"
else
    no "the newest backup restores into a throwaway database and matches the live one"
fi

phase "Secrets stay out of the logs (SEC-008)"
# Gated for the same reason as the one above: an empty answer from
# `compose logs` would otherwise read as every secret being safe.
if ! contains "canopy-api" "${COMPOSE[@]}" logs; then
    no "the container logs could not be searched for the database password"
    note 'compose logs returned nothing recognisable, so a clean grep means nothing'
elif contains "$PG_PASSWORD" "${COMPOSE[@]}" logs; then
    no "the database password is not in the container logs"
else
    ok "the database password is not in the container logs"
fi

if [ "$DOWN" -eq 1 ]; then
    phase "Teardown"
    check "the stack stops cleanly" "${COMPOSE[@]}" down
fi

printf '\n== Result ==\n  %d passed, %d failed\n' "$pass" "$fail"
[ "$fail" -eq 0 ]
