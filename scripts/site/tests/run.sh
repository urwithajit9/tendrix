#!/usr/bin/env bash
# Tests for the site-1 remote-ops scripts, with fakes on PATH: no Pi, no
# board, no network. `ssh` runs its command locally, `sudo` just runs it,
# `dpkg`/`dpkg-query`/`systemctl`/`trowel`/`espflash`/`curl` record what
# they were asked and answer from files under $T.
#
#   ./scripts/site/tests/run.sh
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
site="$(cd "$here/.." && pwd)"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
export T

pass=0; fail=0
ok() { pass=$((pass+1)); printf '  PASS  %s\n' "$*"; }
no() { fail=$((fail+1)); printf '  FAIL  %s\n' "$*"; }

# A here-string, not `| grep -q`: see CLAUDE.md, "cmd | grep -q is unsound
# under set -o pipefail".
has() { grep -qF -- "$1" <<<"$2"; }

# expect <description> <wanted exit status> <command...>; output in $out.
expect() {
    local what="$1" want="$2"; shift 2
    local rc=0
    out="$("$@" 2>&1)" || rc=$?
    if [ "$rc" -eq "$want" ]; then ok "$what (exit $rc)"; else no "$what: exit $rc, wanted $want"; printf '%s\n' "$out" | sed 's/^/        /'; fi
}

# ---------------------------------------------------------------------------
# fakes
# ---------------------------------------------------------------------------
mkdir -p "$T/bin"
fake() { cat >"$T/bin/$1"; chmod +x "$T/bin/$1"; }

fake ssh <<'EOF'
#!/usr/bin/env bash
# Skip options and the host, then run the command here.
while [ $# -gt 0 ]; do
    case "$1" in -o) shift 2 ;; --) shift ;; -*) shift ;; *) shift; break ;; esac
done
echo "ssh $*" >>"$T/calls"
exec bash -c "$*"
EOF
fake scp <<'EOF'
#!/usr/bin/env bash
echo "scp $*" >>"$T/calls"
args=(); for a in "$@"; do case "$a" in -*) ;; *) args+=("${a#*:}") ;; esac; done
dest="${args[-1]}"; unset 'args[-1]'
cp "${args[@]}" "$dest"
EOF
fake sudo <<'EOF'
#!/usr/bin/env bash
exec "$@"
EOF
fake dpkg <<'EOF'
#!/usr/bin/env bash
# dpkg -i <debs...>: "installs" by recording Package=Version.
echo "dpkg $*" >>"$T/calls"
[ "$1" = "-i" ] || exit 1
shift
for d in "$@"; do
    n="$(dpkg-deb -f "$d" Package)"; v="$(dpkg-deb -f "$d" Version)"
    echo "$v" >"$T/installed.$n"
done
EOF
fake dpkg-query <<'EOF'
#!/usr/bin/env bash
n="${*: -1}"
[ -f "$T/installed.$n" ] || exit 1
printf '%s' "$(cat "$T/installed.$n")"
EOF
fake systemctl <<'EOF'
#!/usr/bin/env bash
# is-active <unit>: down if $T/down.<unit> exists, or if the installed
# tendrix-hub version is listed in $T/bad-versions.
echo "systemctl $*" >>"$T/calls"
[ "$1" = "is-active" ] || exit 0
[ -e "$T/down.${*: -1}" ] && { echo failed; exit 3; }
if [ -f "$T/bad-versions" ] && [ -f "$T/installed.tendrix-hub" ] \
   && grep -qxF -- "$(cat "$T/installed.tendrix-hub")" "$T/bad-versions"; then
    echo failed; exit 3
fi
echo active
EOF
fake trowel <<'EOF'
#!/usr/bin/env bash
cat "$T/trowel-status"
EOF
fake curl <<'EOF'
#!/usr/bin/env bash
echo "curl $*" >>"$T/calls"
EOF
fake espflash <<'EOF'
#!/usr/bin/env bash
# flash ... <image>: fails for an image named *noflash*.
# monitor ...: prints the ready marker unless the last image was *broken*.
echo "espflash $*" >>"$T/calls"
case "$1" in
    flash)
        img="${*: -1}"
        case "$img" in *noflash*) echo "espflash: error" >&2; exit 1 ;; esac
        echo "$img" >"$T/on-board" ;;
    monitor)
        case "$(cat "$T/on-board")" in
            *broken*) echo "rst:0x1 boot loop garbage" ;;
            *) echo "I (312) boot: ok"; echo "tendrix: ready" ;;
        esac ;;
esac
EOF
export PATH="$T/bin:$PATH"

healthy_status='india-1

  safety    ok
  supply    off'

reset() {
    rm -f "$T"/calls "$T"/installed.* "$T"/down.* "$T"/bad-versions "$T"/on-board
    printf '%s\n' "$healthy_status" >"$T/trowel-status"
    : >"$T/calls"
}

# Real .debs, so dpkg-deb -f reads real control files.
mkdeb() { # mkdeb <name> <version> -> path
    local d="$T/build/$1-$2"
    mkdir -p "$d/DEBIAN"
    printf 'Package: %s\nVersion: %s\nArchitecture: arm64\nMaintainer: t <t@t>\nDescription: t\n' "$1" "$2" >"$d/DEBIAN/control"
    dpkg-deb --build -Zgzip "$d" "$T/build/${1}_${2}_arm64.deb" >/dev/null
    echo "$T/build/${1}_${2}_arm64.deb"
}
mkdir -p "$T/build"
old="$(mkdeb tendrix-hub 0.1.0-1)"
new="$(mkdeb tendrix-hub 0.2.0-1)"
bad="$(mkdeb tendrix-hub 0.3.0-1)"

export TENDRIX_ETC="$T/etc"
mkdir -p "$TENDRIX_ETC"

# ---------------------------------------------------------------------------
echo "== hub-health.sh =="
reset
expect "healthy hub" 0 "$site/hub-health.sh"
touch "$T/down.tendrix-heartwood"
expect "a unit down is unhealthy" 1 "$site/hub-health.sh"
has "tendrix-heartwood" "$out" && ok "names the unit" || no "names the unit: $out"
reset
printf 'india-1\n\n  SAFETY    unknown — Heartwood has published nothing. Is it running?\n' >"$T/trowel-status"
expect "unknown safety state is unhealthy" 1 "$site/hub-health.sh"
reset
printf 'india-1\n\n  LOCKED OUT  Leak { sensor: SensorId(51) }\n' >"$T/trowel-status"
expect "lockout is exit 2" 2 "$site/hub-health.sh"
reset
touch "$T/down.tendrix-pollen"
expect "pollen ignored while not enrolled" 0 "$site/hub-health.sh"
touch "$TENDRIX_ETC/canopy.toml"
expect "pollen required once enrolled" 1 "$site/hub-health.sh"
rm -f "$TENDRIX_ETC/canopy.toml"

# ---------------------------------------------------------------------------
echo "== heartbeat.sh =="
export TENDRIX_HEARTBEAT_URL="https://hc.example/ping/abc"
reset
expect "healthy: pings" 0 "$site/heartbeat.sh"
calls="$(cat "$T/calls")"
has "curl -fsS -m 10 --retry 3 https://hc.example/ping/abc" "$calls" && ok "success ping sent" || no "success ping: $calls"
reset
printf 'india-1\n\n  LOCKED OUT  Leak { sensor: SensorId(51) }\n' >"$T/trowel-status"
expect "lockout: reports failure" 1 "$site/heartbeat.sh"
calls="$(cat "$T/calls")"
has "https://hc.example/ping/abc/fail" "$calls" && ok "fail ping sent" || no "fail ping: $calls"
reset
touch "$T/down.tendrix-vein"
expect "unit down: reports failure" 1 "$site/heartbeat.sh"
calls="$(cat "$T/calls")"
if has "--retry 3 https://hc.example/ping/abc" "$calls"; then no "sent a success ping while unhealthy"; else ok "no success ping while unhealthy"; fi
reset
expect "no URL: refuses" 2 env -u TENDRIX_HEARTBEAT_URL "$site/heartbeat.sh"
has "curl" "$(cat "$T/calls")" && no "curl ran without a URL" || ok "no curl without a URL"

# ---------------------------------------------------------------------------
echo "== deploy-hub.sh =="
export TENDRIX_DEPLOY_CACHE="$T/cache" TENDRIX_DEPLOY_INCOMING="$T/incoming" TENDRIX_HEALTH_TRIES=2 TENDRIX_HEALTH_WAIT_S=0
seed() { reset; rm -rf "$T/cache" "$T/incoming"; mkdir -p "$T/cache"; echo 0.1.0-1 >"$T/installed.tendrix-hub"; cp "$old" "$T/cache/"; }

seed
expect "dry run" 0 "$site/deploy-hub.sh" --dry-run --host pi "$new"
calls="$(cat "$T/calls")"
if has "dpkg -i" "$calls" || has "scp " "$calls"; then no "dry run changed something: $calls"; else ok "dry run installs and copies nothing"; fi
has "would" "$out" && ok "dry run says what it would do" || no "dry run output: $out"
[ "$(cat "$T/installed.tendrix-hub")" = 0.1.0-1 ] && ok "still 0.1.0-1" || no "version changed"

seed; rm -f "$T/cache/"*
expect "refuses without the previous package kept" 2 "$site/deploy-hub.sh" --host pi "$new"
has "0.1.0-1" "$out" && ok "names the missing version" || no "output: $out"
has "dpkg -i" "$(cat "$T/calls")" && no "installed anyway" || ok "installed nothing"

seed
expect "refuses the version already installed" 2 "$site/deploy-hub.sh" --host pi "$old"

seed
printf '%s\n  watering  valves [ValveId(1)]\n' "$healthy_status" >"$T/trowel-status"
expect "refuses while watering" 2 "$site/deploy-hub.sh" --host pi "$new"

seed
expect "good deploy" 0 "$site/deploy-hub.sh" --host pi "$new"
[ "$(cat "$T/installed.tendrix-hub")" = 0.2.0-1 ] && ok "0.2.0-1 installed" || no "installed $(cat "$T/installed.tendrix-hub")"
[ -f "$T/cache/tendrix-hub_0.2.0-1_arm64.deb" ] && [ -f "$T/cache/tendrix-hub_0.1.0-1_arm64.deb" ] \
    && ok "both packages kept" || no "cache: $(ls "$T/cache")"

seed
echo 0.3.0-1 >"$T/bad-versions"
expect "bad deploy rolls back" 1 "$site/deploy-hub.sh" --host pi "$bad"
[ "$(cat "$T/installed.tendrix-hub")" = 0.1.0-1 ] && ok "back on 0.1.0-1" || no "installed $(cat "$T/installed.tendrix-hub")"

seed
printf '0.3.0-1\n0.1.0-1\n' >"$T/bad-versions"
expect "rollback that does not recover is exit 3" 3 "$site/deploy-hub.sh" --host pi "$bad"

# ---------------------------------------------------------------------------
echo "== flash-device.sh =="
export TENDRIX_FW_DIR="$T/fw" FLASH_CHECK_S=2
port="$T/ttyACM0"; : >"$port"
img() { printf 'ELF %s' "$1" >"$T/build/$1.elf"; echo "$T/build/$1.elf"; }
good1="$(img stem-v1)"; good2="$(img stem-v2)"; broken="$(img stem-broken)"; noflash="$(img stem-noflash)"

reset; rm -rf "$T/fw"
expect "dry run" 0 "$site/flash-device.sh" --dry-run --device stem-a --port "$port" "$good1"
has "espflash" "$(cat "$T/calls")" && no "dry run ran espflash" || ok "dry run ran no espflash"
has "would" "$out" && ok "dry run says what it would do" || no "dry run output: $out"

reset; rm -rf "$T/fw"
expect "first flash, no last-good yet" 0 "$site/flash-device.sh" --device stem-a --port "$port" "$good1"
cmp -s "$good1" "$T/fw/stem-a/last-good.elf" && ok "v1 is last-good" || no "last-good not v1"

expect "second good flash" 0 "$site/flash-device.sh" --device stem-a --port "$port" "$good2"
cmp -s "$good2" "$T/fw/stem-a/last-good.elf" && ok "v2 is last-good" || no "last-good not v2"

expect "broken image is rolled back" 1 "$site/flash-device.sh" --device stem-a --port "$port" "$broken"
cmp -s "$good2" "$T/fw/stem-a/last-good.elf" && ok "last-good still v2" || no "last-good changed"
has "$T/fw/stem-a/last-good.elf" "$(cat "$T/on-board")" && ok "board runs last-good" || no "board runs $(cat "$T/on-board")"

expect "failed write is rolled back" 1 "$site/flash-device.sh" --device stem-a --port "$port" "$noflash"

rm -rf "$T/fw"
expect "broken image with nothing to restore is exit 3" 3 "$site/flash-device.sh" --device stem-a --port "$port" "$broken"
[ -e "$T/fw/stem-a/last-good.elf" ] && no "a broken image became last-good" || ok "broken image not kept"

expect "missing image is a usage error" 2 "$site/flash-device.sh" --device stem-a --port "$port" "$T/nope.elf"
expect "missing port is a usage error" 2 "$site/flash-device.sh" --device stem-a --port "$T/nope" "$good1"
expect "device name must be a plain name" 2 "$site/flash-device.sh" --device ../x --port "$port" "$good1"

# ---------------------------------------------------------------------------
# make-certs.sh — real openssl, no fakes: the certificates are the test.
# ---------------------------------------------------------------------------
echo "make-certs.sh"
C="$T/certs"
expect "issues a CA, the hub and two devices" 0 "$site/make-certs.sh" --out "$C" --hub-ip 192.168.1.10 stem-a sensor-a
for d in stem-a sensor-a; do
    for f in ca.pem cert.pem key.pem; do [ -s "$C/devices/$d/$f" ] && ok "$d/$f" || no "$d/$f missing"; done
    v="$(openssl verify -CAfile "$C/ca.pem" -purpose sslclient "$C/devices/$d/cert.pem" 2>&1)" && ok "$d chains to the site CA as a client" || no "$d: $v"
    has "CN=$d" "$(openssl x509 -noout -subject -nameopt compat -in "$C/devices/$d/cert.pem")" && ok "$d CN is its device id (Vein's ACL username)" || no "$d CN wrong"
done
v="$(openssl verify -CAfile "$C/ca.pem" -purpose sslserver "$C/hub/vein.pem" 2>&1)" && ok "vein.pem chains as a server" || no "vein: $v"
has "IP Address:192.168.1.10" "$(openssl x509 -noout -ext subjectAltName -in "$C/hub/vein.pem")" && ok "vein.pem names the hub's IP" || no "no IP SAN"
cmp -s "$C/ca.pem" "$C/hub/tendrix-device-ca.pem" && ok "hub trusts the same CA" || no "hub CA differs"
[ "$(stat -c %a "$C/ca.key")" = 600 ] && ok "CA key is 0600" || no "CA key mode $(stat -c %a "$C/ca.key")"

ca_before="$(sha256sum <"$C/ca.pem")"; stem_before="$(sha256sum <"$C/devices/stem-a/cert.pem")"
expect "a second run adds a device" 0 "$site/make-certs.sh" --out "$C" --hub-ip 192.168.1.10 stem-a spare-a
[ "$ca_before" = "$(sha256sum <"$C/ca.pem")" ] && ok "the CA is kept, not replaced" || no "CA was regenerated: every device is now untrusted"
[ "$stem_before" = "$(sha256sum <"$C/devices/stem-a/cert.pem")" ] && ok "an issued device is left alone" || no "stem-a reissued"
[ -s "$C/devices/spare-a/cert.pem" ] && ok "spare-a issued" || no "spare-a missing"

expect "a device id that would change the topic is refused" 2 "$site/make-certs.sh" --out "$C" --hub-ip 192.168.1.10 'stem/a'
expect "a wildcard id is refused" 2 "$site/make-certs.sh" --out "$C" --hub-ip 192.168.1.10 'stem+'
expect "no hub IP is a usage error" 2 "$site/make-certs.sh" --out "$C" stem-a

# ---------------------------------------------------------------------------
# probe-cal.sh — the sensor board's logged raw medians to TENDRIX_PROBES.
# ---------------------------------------------------------------------------
echo "probe-cal.sh"
L="$T/cal"; mkdir -p "$L"
line() { printf 'I (%s) sensor: raw medians gpio0..6: [%s]\n' "$RANDOM" "$1"; }
{ line "Some(3100), Some(3050), None, None, None, None, None"
  line "Some(3104), Some(3048), None, None, None, None, None"
  line "Some(3098), Some(3052), None, None, None, None, None"; } >"$L/air.log"
{ line "Some(1400), Some(1380), None, None, None, None, None"
  line "Some(1402), Some(1900), None, None, None, None, None"
  line "Some(1398), Some(1379), None, None, None, None, None"
  line "Some(1401), Some(1381), None, None, None, None, None"; } >"$L/water.log"
expect "two probes calibrate" 0 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/water.log" 1@0 2@1
has "TENDRIX_PROBES=1@0:3100:1400,2@1:3050:1380" "$out" && ok "medians per pin, the 1900 spike ignored" || no "wrong list: $out"

# espflash monitor colours its output; the counts must still be found.
printf '\033[0;32m%s\033[0m\n' "$(line "Some(3100), Some(3050), None, None, None, None, None")" >"$L/colour.log"
cat "$L/colour.log" "$L/colour.log" "$L/colour.log" >"$L/air-colour.log"
expect "colour codes are ignored" 0 "$site/probe-cal.sh" --air "$L/air-colour.log" --water "$L/water.log" 1@0

{ line "Some(1500), Some(1380), None, None, None, None, None"; } >"$L/one.log"
expect "fewer than three readings is refused" 1 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/one.log" 1@0
for _ in 1 2 3; do line "Some(3000), Some(2900), None, None, None, None, None"; done >"$L/damp.log"
expect "a span of 150 counts is refused (probe not really in water)" 1 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/damp.log" 2@1
expect "a pin that never read is refused" 1 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/water.log" 3@2
for _ in 1 2 3; do line "Some(4060), Some(3050), None, None, None, None, None"; done >"$L/rail.log"
expect "a probe within 40 counts of the rail is refused (unplugged)" 1 "$site/probe-cal.sh" --air "$L/rail.log" --water "$L/water.log" 1@0
expect "wet above dry is refused" 1 "$site/probe-cal.sh" --air "$L/water.log" --water "$L/air.log" 1@0
expect "a pin outside ADC1 is a usage error" 2 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/water.log" 1@7
expect "a pin used twice is a usage error" 2 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/water.log" 1@0 2@0
expect "a sensor id used twice is a usage error" 2 "$site/probe-cal.sh" --air "$L/air.log" --water "$L/water.log" 1@0 1@1
expect "a missing log is a usage error" 2 "$site/probe-cal.sh" --air "$L/nope.log" --water "$L/water.log" 1@0

echo
echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
