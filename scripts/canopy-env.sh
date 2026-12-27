#!/usr/bin/env bash
# Write infra/canopy/.env for local development (CLD-008).
#
# `.env.example` leaves every secret blank on purpose, so it cannot be used
# as-is — which is right for a VPS and useless for `make canopy-dev`. This
# fills the blanks with generated values the first time and then leaves the
# file alone, so a developer's stack keeps its database across restarts.
set -euo pipefail

cd "$(dirname "$0")/.."
ENV_FILE="infra/canopy/.env"

if [ -f "$ENV_FILE" ]; then
    echo "$ENV_FILE exists; leaving it alone"
    exit 0
fi

secret() { head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n'; }

# Fill in any KEY= line whose name looks like a secret; copy everything else.
awk -v p="$(secret)" -v e="$(secret)" '
    /^[A-Z_]+=$/ {
        split($0, kv, "=")
        # An `_ID` names a key; it is not one.
        if (kv[1] ~ /PASSWORD|PASSPHRASE|SECRET|KEY|COOKIE/ && kv[1] !~ /_ID$/) {
            print kv[1] "=" (kv[1] == "POSTGRES_PASSWORD" ? p : e)
            next
        }
    }
    { print }
' infra/canopy/.env.example > "$ENV_FILE"

chmod 600 "$ENV_FILE"
echo "wrote $ENV_FILE with generated secrets"

# Variables that are meant to be empty. Each one has to be a deliberate
# entry here, so that a blank nobody intended is still caught below.
#
#   CANOPY_SMTP_URL — empty means "write the mail to the log", which is what
#   local development wants. P3-T12 gives it a value.
#   CANOPY_APNS_* — push to iOS is off until the owner has an Apple key.
OPTIONAL='CANOPY_SMTP_URL BACKUP_OFFSITE CANOPY_APNS_KEY_ID CANOPY_APNS_TEAM_ID CANOPY_APNS_TOPIC CANOPY_APNS_URL'

# Anything else still blank would have Compose refuse to start with
# `${VAR:?...}`, which is the right failure but a confusing one here: it
# would mean this script and .env.example disagree about what a secret is
# called.
still_empty="$(grep -nE '^[A-Z_]+=$' "$ENV_FILE" | grep -vE ":(${OPTIONAL// /|})=$" || true)"
if [ -n "$still_empty" ]; then
    echo "these are still empty in $ENV_FILE:" >&2
    echo "$still_empty" >&2
    exit 1
fi
