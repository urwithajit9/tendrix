#!/usr/bin/env bash
# Deploy hub .deb packages to the site-1 Pi over Tailscale, and roll back if
# the hub is not healthy afterwards (plan §7). Run from a laptop.
#
#   ./scripts/site/deploy-hub.sh --host tendrix-pi tendrix-hub_0.2.0-1_arm64.deb
#   ./scripts/site/deploy-hub.sh --dry-run --host tendrix-pi tendrix-hub_*.deb
#
# Refuses (exit 2) unless, for every package:
#   * it is installed on the Pi now, at a different version, and
#   * that installed version's .deb is kept in the Pi's cache
#     ($TENDRIX_DEPLOY_CACHE, default /var/cache/tendrix-deploy).
# Also refuses while a valve is open: restarting Heartwood mid-run closes
# the valve (safe), but a deploy should not be what ends a watering run.
#
# Exit 0 deployed and healthy; 1 unhealthy, rolled back and healthy again;
# 2 refused or usage; 3 rolled back and STILL unhealthy (look at the camera,
# then `ssh <host> sudo journalctl -u 'tendrix-*'`).
#
# --dry-run runs every read-only check on the Pi and prints what it would
# copy and install, changing nothing.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
cache="${TENDRIX_DEPLOY_CACHE:-/var/cache/tendrix-deploy}"
incoming="${TENDRIX_DEPLOY_INCOMING:-tendrix-incoming}" # relative to the ssh user's home
tries="${TENDRIX_HEALTH_TRIES:-12}"
wait_s="${TENDRIX_HEALTH_WAIT_S:-5}"

usage() { echo "usage: $0 [--dry-run] --host <tailscale host> <package.deb>..." >&2; exit 2; }
die() { echo "refused: $*" >&2; exit 2; }

host=""; dry=0; debs=()
while [ $# -gt 0 ]; do
    case "$1" in
        --host) host="${2:-}"; shift 2 || usage ;;
        --dry-run) dry=1; shift ;;
        -h|--help) usage ;;
        -*) usage ;;
        *) debs+=("$1"); shift ;;
    esac
done
[ -n "$host" ] && [ "${#debs[@]}" -gt 0 ] || usage

# Every argument quoted for the remote shell, so a path is never re-split.
remote() { ssh -o BatchMode=yes -- "$host" "$(printf '%q ' "$@")"; }
health() { ssh -o BatchMode=yes -- "$host" 'sudo bash -s' <"$here/hub-health.sh"; }
act() { # mutating step: run it, or say it would
    if [ "$dry" -eq 1 ]; then echo "would: $*"; else "$@"; fi
}

new_files=(); prev_files=()
for deb in "${debs[@]}"; do
    [ -f "$deb" ] || die "no such file: $deb"
    name="$(dpkg-deb -f "$deb" Package)"
    ver="$(dpkg-deb -f "$deb" Version)"
    prev="$(remote dpkg-query -W --showformat='${Version}' "$name")" \
        || die "$name is not installed on $host; install it by hand the first time"
    [ "$prev" != "$ver" ] || die "$name $ver is already installed"
    # dpkg drops the epoch from file names.
    kept="$(remote find "$cache" -maxdepth 1 -name "${name}_${prev#*:}_*.deb")" || kept=""
    kept="${kept%%$'\n'*}"
    [ -n "$kept" ] || die "$name $prev (the installed version) is not kept in $host:$cache; copy its .deb there first"
    echo "$name: $prev -> $ver (rollback: $kept)"
    new_files+=("$cache/$(basename "$deb")"); prev_files+=("$kept")
done

status="$(remote sudo trowel status)" || die "trowel status failed on $host"
if grep -qF "watering" <<<"$status"; then
    die "a valve is open; try again when the run has finished"
fi

pre=0; why="$(health)" || pre=$?
echo "before: $why"

# Healthy, or locked out both before and after: a deploy must not create a
# lockout (a lost safety state starts locked, HUB-012).
wait_healthy() {
    local i rc
    for ((i = 0; i < tries; i++)); do
        rc=0; why="$(health)" || rc=$?
        if [ "$rc" -eq 0 ] || { [ "$rc" -eq 2 ] && [ "$pre" -eq 2 ]; }; then
            echo "after: $why"; return 0
        fi
        sleep "$wait_s"
    done
    echo "after: $why"
    return 1
}

act remote mkdir -p "$incoming"
act scp -q -- "${debs[@]}" "$host:$incoming/"
for deb in "${debs[@]}"; do
    act remote sudo install -D -m 644 "$incoming/$(basename "$deb")" "$cache/$(basename "$deb")"
done
act remote sudo dpkg -i "${new_files[@]}"
if [ "$dry" -eq 1 ]; then
    echo "dry run: nothing changed"
    exit 0
fi

if wait_healthy; then
    echo "deployed"
    exit 0
fi

echo "unhealthy after deploy; rolling back to ${prev_files[*]}" >&2
remote sudo dpkg -i "${prev_files[@]}" || true
if wait_healthy; then
    echo "rolled back" >&2
    exit 1
fi
echo "ROLLED BACK AND STILL UNHEALTHY" >&2
exit 3
