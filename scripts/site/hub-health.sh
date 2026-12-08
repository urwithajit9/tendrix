#!/usr/bin/env bash
# Is the hub healthy? Runs on the Pi, as root (trowel needs the broker token).
# Used by heartbeat.sh and, over ssh, by deploy-hub.sh.
#
#   exit 0  every service active and Heartwood reports "safety ok"
#   exit 1  a service down, trowel status failing, or safety unknown
#   exit 2  services up but Heartwood is LOCKED OUT (water off; a person
#           must look, SAF-021)
#
# One line on stdout says why.
set -euo pipefail

etc="${TENDRIX_ETC:-/etc/tendrix}"
units=(tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api)
# Pollen exits when the hub is not enrolled with Canopy, which is normal here
# until January (plan §7).
[ -e "$etc/canopy.toml" ] && units+=(tendrix-pollen)

for u in "${units[@]}"; do
    if ! systemctl is-active --quiet "$u"; then
        echo "unhealthy: $u is not active"
        exit 1
    fi
done

if ! status="$(trowel status 2>&1)"; then
    echo "unhealthy: trowel status failed: ${status##*$'\n'}"
    exit 1
fi
# Here-strings, not pipes: `cmd | grep -q` is unsound under pipefail.
if grep -qF "SAFETY    unknown" <<<"$status"; then
    echo "unhealthy: Heartwood has published no safety state"
    exit 1
fi
if grep -qF "LOCKED OUT" <<<"$status"; then
    echo "locked out: $(grep -F "LOCKED OUT" <<<"$status" | sed 's/^ *//')"
    exit 2
fi
if ! grep -qF "safety    ok" <<<"$status"; then
    echo "unhealthy: trowel status did not say safety ok"
    exit 1
fi
echo "healthy"
