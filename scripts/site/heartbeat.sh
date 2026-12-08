#!/usr/bin/env bash
# Dead-man heartbeat (plan §3, layer 7). Run by tendrix-heartbeat.timer.
#
# Pings TENDRIX_HEARTBEAT_URL only when hub-health.sh says the hub is healthy,
# so silence means "hub, Heartwood or network is down" and the checker
# (healthchecks.io) emails the owner. An unhealthy or locked-out hub also
# pings <URL>/fail with the reason, which healthchecks.io turns into an
# immediate email instead of one after the grace period: on this site that
# email is how the owner hears of a leak lockout (drill 5).
#
# The URL comes from /etc/tendrix-site/heartbeat.env (EnvironmentFile=), not
# from this repository: it is a secret in the sense that anyone holding it
# can fake a healthy hub.
set -euo pipefail

url="${TENDRIX_HEARTBEAT_URL:-}"
if [ -z "$url" ]; then
    echo "TENDRIX_HEARTBEAT_URL is not set (see /etc/tendrix-site/heartbeat.env)" >&2
    exit 2
fi

rc=0
why="$("$(dirname "$0")/hub-health.sh")" || rc=$?
if [ "$rc" -eq 0 ]; then
    curl -fsS -m 10 --retry 3 "$url" >/dev/null
    exit 0
fi
echo "$why" >&2
# Best effort: if the network is what failed, silence does the job anyway.
curl -fsS -m 10 --retry 3 --data-raw "$why" "$url/fail" >/dev/null || true
exit 1
