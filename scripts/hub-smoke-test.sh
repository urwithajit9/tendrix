#!/usr/bin/env bash
# Proves a Tendrix .deb installs and runs on a real Raspberry Pi (P1-T16a).
#
# This answers one question: **does the package produce a working hub?**
# It does not measure anything. NFR-001 and NFR-002 are specified on a CM5
# (HW-040, spec 02 §2.5), and numbers recorded on another board would be
# filed against hardware that will never ship — so any timing printed below
# is marked informational and belongs in P1-T16b, not here.
#
# Everything it checks is architecture-portable, which is why it is worth
# running on whatever arm64 Pi is to hand: the four faults that made the
# first package unstartable (DEVELOPMENT.md finding 43) were all of this
# kind, and none of them was Pi-5-specific.
#
#   sudo ./hub-smoke-test.sh --deb tendrix-hub_0.1.0-1_arm64.deb
#
# It installs a package and starts services, so it is for a test machine,
# not a hub that is looking after a real garden. It refuses to run if it
# finds a configured site.
set -uo pipefail

DEB=""
KEEP=0
REPORT="tendrix-smoke-$(date +%Y%m%d-%H%M%S).txt"

usage() {
    cat <<EOF
usage: sudo $0 --deb <package.deb> [--keep]

  --deb <path>   the package to install
  --keep         leave the hub installed and running afterwards
                 (default: purge, so the machine is as it was)
EOF
    exit 2
}

while [ $# -gt 0 ]; do
    case "$1" in
        --deb) DEB="${2:-}"; shift 2 || usage ;;
        --keep) KEEP=1; shift ;;
        -h|--help) usage ;;
        *) echo "unknown argument: $1" >&2; usage ;;
    esac
done
[ -n "$DEB" ] || usage
[ -f "$DEB" ] || { echo "no such file: $DEB" >&2; exit 2; }
[ "$(id -u)" -eq 0 ] || { echo "run with sudo: it installs a package" >&2; exit 2; }

pass=0; fail=0; skip=0
say()  { printf '%s\n' "$*" | tee -a "$REPORT"; }
ok()   { pass=$((pass+1)); say "  PASS  $*"; }
no()   { fail=$((fail+1)); say "  FAIL  $*"; }
meh()  { skip=$((skip+1)); say "  SKIP  $*"; }
note() { say "        $*"; }
phase(){ say ""; say "== $* =="; }

check() { # check "<description>" <command...>
    local what="$1"; shift
    if "$@" >/dev/null 2>&1; then ok "$what"; else no "$what"; fi
}

# ---------------------------------------------------------------------------
phase "The machine"
# ---------------------------------------------------------------------------
if [ -r /proc/device-tree/model ]; then
    MODEL="$(tr -d '\0' < /proc/device-tree/model)"
else
    MODEL="not a device-tree machine"
fi
ARCH="$(dpkg --print-architecture)"
MEM="$(awk '/MemTotal/ {printf "%.1f GB", $2/1024/1024}' /proc/meminfo)"
OS="$(. /etc/os-release 2>/dev/null && echo "$PRETTY_NAME")"
KERNEL="$(uname -r)"
note "model   $MODEL"
note "arch    $ARCH"
note "memory  $MEM"
note "os      $OS"
note "kernel  $KERNEL"

# Compared against the package rather than hardcoded, so this script can be
# rehearsed on a development machine with the amd64 build before anyone
# carries it to a Pi.
DEB_ARCH="$(dpkg-deb -f "$DEB" Architecture 2>/dev/null || echo '?')"
note "package $DEB_ARCH"
if [ "$ARCH" = "$DEB_ARCH" ]; then
    ok "the package architecture matches this machine"
else
    no "this machine is $ARCH and the package is $DEB_ARCH — it will not install"
    if [ "$DEB_ARCH" = "arm64" ]; then
        note "A Pi 4 and a Pi 5 both run 32-bit Raspberry Pi OS happily, and"
        note "an arm64 package will not install on it. Reimage with the"
        note "64-bit edition (dpkg --print-architecture should say arm64)."
    fi
    say ""; say "stopping: nothing below can succeed."
    exit 1
fi

case "$MODEL" in
    *"Compute Module 5"*|*"Pi 5"*) note "this is the target platform (HW-040)" ;;
    *) note "NOTE: not the CM5/Pi 5 of HW-040. Good for this test, which only"
       note "      checks that the package works; NFR numbers belong on the"
       note "      target (P1-T16b)." ;;
esac

# Refuse to disturb a hub that is actually looking after something.
if [ -s /etc/tendrix/site.toml ]; then
    say ""
    say "/etc/tendrix/site.toml already exists — this looks like a configured hub."
    say "Refusing to run. Use a spare machine, or move that file aside first."
    exit 1
fi

# ---------------------------------------------------------------------------
phase "Install"
# ---------------------------------------------------------------------------
if apt-get install -y --no-install-recommends "$(realpath "$DEB")" >>"$REPORT" 2>&1; then
    ok "the package installs, with its dependencies"
else
    no "installation failed — see $REPORT"
    exit 1
fi

for b in tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api trowel; do
    check "/usr/bin/$b is installed" test -x "/usr/bin/$b"
done

# Every binary must actually run on this CPU. `--help` is enough to prove the
# dynamic linker and the architecture agree; a wrong-arch binary fails here
# rather than later inside systemd with a confusing status.
if /usr/bin/trowel --help >/dev/null 2>&1; then
    ok "the binaries execute on this CPU"
else
    no "trowel --help failed — wrong architecture, or a missing shared library"
    note "$(/usr/bin/trowel --help 2>&1 | head -3)"
fi

# ---------------------------------------------------------------------------
phase "Users and directories (SEC-006)"
# ---------------------------------------------------------------------------
check "group 'tendrix' exists" getent group tendrix
for u in tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api; do
    if getent passwd "$u" >/dev/null; then
        shell="$(getent passwd "$u" | cut -d: -f7)"
        case "$shell" in
            */nologin|*/false) ok "user $u exists and cannot log in" ;;
            *) no "user $u has a login shell ($shell)" ;;
        esac
    else
        no "user $u was not created — its unit will fail to start"
    fi
done

# Each service writes only its own directory: one able to write Heartwood's
# saved state could corrupt it, and a corrupt file starts the hub locked out
# (HUB-012).
for pair in "heartwood:tendrix-heartwood" "cambium:tendrix-cambium" \
            "rings:tendrix-rings" "api:tendrix-api"; do
    d="/var/lib/tendrix/${pair%%:*}"; owner="${pair##*:}"
    if [ -d "$d" ]; then
        actual="$(stat -c '%U' "$d")"
        mode="$(stat -c '%a' "$d")"
        if [ "$actual" = "$owner" ]; then
            ok "$d belongs to $owner (mode $mode)"
        else
            no "$d belongs to $actual, expected $owner"
        fi
    else
        no "$d was not created"
    fi
done

# ---------------------------------------------------------------------------
phase "Units"
# ---------------------------------------------------------------------------
for u in tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api; do
    if systemctl list-unit-files "$u.service" --no-legend | grep -q "$u"; then
        state="$(systemctl is-enabled "$u.service" 2>/dev/null || true)"
        if [ "$state" = "enabled" ]; then
            ok "$u.service is installed and enabled"
        else
            no "$u.service is installed but $state — it will not start at boot"
        fi
    else
        no "$u.service was not installed"
    fi
done

# The package must not start anything before the hub is configured: there is
# no site.toml yet, so every service would fail and fill the journal with
# errors that are not the problem.
running=0
for u in tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api; do
    systemctl is-active --quiet "$u.service" && running=$((running+1))
done
if [ "$running" -eq 0 ]; then
    ok "nothing was started before the hub was configured"
else
    no "$running service(s) started on install, before site.toml exists"
fi

# ---------------------------------------------------------------------------
phase "Configure"
# ---------------------------------------------------------------------------
install -m 644 /etc/tendrix/site.toml.example /etc/tendrix/site.toml
sed -i 's/^site_id = .*/site_id = "smoke"/' /etc/tendrix/site.toml
install -m 644 /etc/tendrix/heartwood.toml.example /etc/tendrix/heartwood.toml
ok "site.toml and heartwood.toml written from the shipped examples"

# The examples have to survive the validator the services run on them, or a
# first install is a debugging session before anything is watered.
if tendrix-vein check >>"$REPORT" 2>&1; then
    ok "the configuration validates (tendrix-vein check)"
else
    no "the shipped example configuration does not validate"
    note "$(tail -3 "$REPORT")"
fi

# ---------------------------------------------------------------------------
phase "Start"
# ---------------------------------------------------------------------------
BOOT_START=$(date +%s)
BROKER_UP=0
systemctl start tendrix-vein.service >/dev/null 2>&1
sleep 3
if systemctl is-active --quiet tendrix-vein.service; then
    ok "the broker starts"
    BROKER_UP=1
else
    no "tendrix-vein did not start"
    # The whole message, not a tail of five lines: the reason a hub will not
    # start is the single most useful thing this script can print, and
    # truncating it once cost a round trip.
    journalctl -u tendrix-vein -n 30 --no-pager 2>/dev/null \
        | grep -E 'vein failed|Permission|No such|error' | tail -5 \
        | while read -r l; do note "$l"; done
fi

# Vein writes one token per principal; each unit takes its own with
# LoadCredential, so no service can read another's (PRO-033, SAF-001).
# Gated on the broker actually running. This check passed once while Vein was
# dead on every restart, because `tendrix-vein check` had created the files as
# a side effect — a pass that proved nothing, which is the failure mode this
# whole script exists to catch in the product.
if [ "$BROKER_UP" -eq 0 ]; then
    meh "broker tokens — the broker never started, so nothing to check"
elif [ -d /var/lib/tendrix/vein/tokens ]; then
    ok "per-service broker tokens were written"
    bad=0
    for f in /var/lib/tendrix/vein/tokens/*; do
        m="$(stat -c '%a' "$f")"
        case "$(basename "$f"):$m" in
            trowel:640|trowel:600) ;;
            *:600) ;;
            *) bad=$((bad+1)); note "$(basename "$f") is mode $m" ;;
        esac
    done
    [ "$bad" -eq 0 ] && ok "token files are owner-readable only" \
                     || no "$bad token file(s) are more readable than they should be"
else
    no "no token directory — every service will be refused by the broker"
fi

systemctl start tendrix-heartwood.service tendrix-cambium.service \
                tendrix-rings.service tendrix-api.service >/dev/null 2>&1
sleep 5
SERVICES_UP=0
for u in tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api; do
    if systemctl is-active --quiet "$u.service"; then
        ok "$u is running"
        SERVICES_UP=$((SERVICES_UP+1))
    else
        no "$u is not running"
        journalctl -u "$u" -n 20 --no-pager 2>/dev/null \
            | grep -E 'failed|Permission|No such|refused|error' | tail -3 \
            | while read -r l; do note "$l"; done
    fi
done

# Starting is not the same as working. Heartwood only persists when
# something changes, so a unit without write access to its own state
# directory started cleanly and was one valve away from failing to save a
# lockout (HUB-012). It now writes at startup, and this is where that is
# checked — along with every other service's state actually appearing.
for pair in "heartwood:heartwood.state" "cambium:cambium.db" "rings:rings.db"; do
    svc="${pair%%:*}"; file="/var/lib/tendrix/${svc}/${pair##*:}"
    if [ ! -d "/var/lib/tendrix/$svc" ]; then
        no "/var/lib/tendrix/$svc does not exist"
    elif [ -s "$file" ]; then
        ok "$svc wrote its state to $(basename "$file")"
    else
        no "$svc started but wrote no state to $file — it cannot, and will"
        note "      fail at the first thing that matters"
    fi
done

# The failure a fresh install used to produce: services up, looping on "not
# authorised", with nothing obviously wrong. Only meaningful once something
# has tried to connect — otherwise the absence of a refusal says nothing,
# and this reported a cheerful pass while the whole hub was down.
if [ "$SERVICES_UP" -eq 0 ]; then
    meh "broker authentication — no service got far enough to try"
elif journalctl -u tendrix-vein --since "-2 min" --no-pager 2>/dev/null \
       | grep -q "not authorised"; then
    no "a service was refused by the broker (check LoadCredential and the tokens)"
elif journalctl -u tendrix-vein --since "-2 min" --no-pager 2>/dev/null \
       | grep -q "New client connected"; then
    ok "every service that connected was accepted by the broker"
else
    meh "broker authentication — the broker logged no connections either way"
fi

# ---------------------------------------------------------------------------
phase "Sandboxing (SEC-006)"
# ---------------------------------------------------------------------------
# systemd scores 0–10, lower is better; it calls anything under 5 "OK" or
# better. A heavily sandboxed unit (SEC-006) should be well inside that, so
# the number is asserted rather than printed — the first version pulled the
# wrong field, printed the word "for", and passed because that was not empty.
MAX_EXPOSURE=5
if command -v systemd-analyze >/dev/null; then
    for u in tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api; do
        score="$(systemd-analyze security "$u.service" 2>/dev/null \
                  | grep -oE 'exposure level for [^:]+: [0-9]+\.[0-9]+' \
                  | grep -oE '[0-9]+\.[0-9]+$')"
        if [ -z "$score" ]; then
            meh "systemd-analyze gave no exposure score for $u"
        elif awk "BEGIN {exit !($score <= $MAX_EXPOSURE)}"; then
            ok "$u is confined (exposure $score, systemd's scale, lower is better)"
        else
            no "$u exposure is $score, above $MAX_EXPOSURE — the sandbox is not doing its job"
        fi
    done
else
    meh "systemd-analyze is not installed"
fi

# ---------------------------------------------------------------------------
phase "The hub answers"
# ---------------------------------------------------------------------------
if trowel status >>"$REPORT" 2>&1; then
    ok "trowel status runs"
    if trowel status 2>/dev/null | grep -q "safety    ok"; then
        ok "Heartwood has published its safety state"
    else
        no "Heartwood has published no safety state — the app would show 'unknown'"
    fi
else
    no "trowel status failed"
fi

TOKEN="$(trowel pair 2>/dev/null | awk '/^ {4}[A-Za-z0-9_-]{20,}$/ {print $1; exit}')"
if [ -n "$TOKEN" ]; then
    ok "trowel pair issues a token"
    if grep -rq "$TOKEN" /var/lib/tendrix/ 2>/dev/null; then
        no "the token was stored in the clear (HUB-073: bundles are sent to people)"
    else
        ok "the token is not stored in the clear"
    fi
    code="$(curl -sk -o /dev/null -w '%{http_code}' \
            -H "Authorization: Bearer $TOKEN" \
            https://127.0.0.1:8443/local/v1/sites/smoke 2>/dev/null)"
    [ "$code" = "200" ] && ok "the local API answers over HTTPS on :8443 (HUB-060)" \
                        || no "the local API returned $code on :8443"
    code="$(curl -sk -o /dev/null -w '%{http_code}' \
            https://127.0.0.1:8443/local/v1/sites/smoke 2>/dev/null)"
    [ "$code" = "401" ] && ok "the local API refuses an unauthenticated request" \
                        || no "an unauthenticated request got $code, expected 401"
else
    no "trowel pair issued no token"
fi

if trowel bundle --out /tmp/smoke-bundle.tar.gz >>"$REPORT" 2>&1; then
    ok "trowel bundle builds a diagnostic archive"
    if [ -n "$TOKEN" ] && zgrep -q "$TOKEN" /tmp/smoke-bundle.tar.gz 2>/dev/null; then
        no "the bundle contains the API token (HUB-073)"
    else
        ok "the bundle does not contain the API token"
    fi
    rm -f /tmp/smoke-bundle.tar.gz
else
    no "trowel bundle failed"
fi

# ---------------------------------------------------------------------------
phase "Informational (not NFR evidence)"
# ---------------------------------------------------------------------------
note "NFR-001 and NFR-002 are specified on a CM5 with 4 GB (HW-040)."
note "Anything below is a sanity check on this board, not a measurement"
note "against the requirement. P1-T16b records those on the target."
if [ "$BROKER_UP" -eq 1 ] && [ "$SERVICES_UP" -eq 4 ]; then
    RSS=$(ps -o rss= -C tendrix-vein,tendrix-heartwood,tendrix-cambium,tendrix-rings,tendrix-api 2>/dev/null \
          | awk '{s+=$1} END {printf "%.0f", s/1024}')
    note "resident memory, all services: ${RSS:-?} MB   (CM5 budget is < 150 MB)"
    note "broker start to all five up: $(( $(date +%s) - BOOT_START )) s"
else
    note "no figures: the hub did not come up, so any number here would be"
    note "the duration of a failure rather than of a hub running."
fi
if [ -c /dev/rtc0 ] || [ -e /sys/class/rtc/rtc0 ]; then
    note "an RTC is present (HW-042)"
else
    note "no RTC on this board (HW-042 requires one): after a power cut with"
    note "no internet this hub cannot know the time, and daily budgets"
    note "(SAF-003), quiet hours (PRD-017) and Stem leases (FW-050) all"
    note "depend on it. Expected on a Pi 4; the CM5 carrier and Pi 5 have one."
fi

# ---------------------------------------------------------------------------
phase "Result"
# ---------------------------------------------------------------------------
say "$pass passed, $fail failed, $skip skipped"
say "model: $MODEL / $ARCH / $MEM"
say "full log: $REPORT"

if [ "$KEEP" -eq 1 ]; then
    say ""
    say "Left installed and running (--keep). To remove:"
    say "  sudo systemctl stop 'tendrix-*' && sudo apt-get purge -y tendrix-hub"
    say "  sudo rm -rf /var/lib/tendrix   # the garden's history; removed by hand on purpose"
else
    phase "Cleaning up"
    systemctl stop 'tendrix-*' >/dev/null 2>&1
    apt-get purge -y tendrix-hub >>"$REPORT" 2>&1
    # postrm leaves these deliberately (a purge must not throw away a
    # garden's history), so the test removes what the test created.
    rm -rf /var/lib/tendrix /etc/tendrix
    ok "removed"
fi

[ "$fail" -eq 0 ]
