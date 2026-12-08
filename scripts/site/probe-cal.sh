#!/usr/bin/env bash
# Turns the sensor board's logged raw counts into its TENDRIX_PROBES line
# (HW-008). On the bench, with the board built with TENDRIX_PROBES empty:
#
#   espflash monitor --port /dev/ttyACM0 | tee air.log     # probes in air, ~1 min
#   espflash monitor --port /dev/ttyACM0 | tee water.log   # probes in a glass of water
#   probe-cal.sh --air air.log --water water.log 1@0 2@1    # sensor id @ GPIO
#
# Prints TENDRIX_PROBES=1@0:<dry>:<wet>,… for the build (RUNBOOK §4.1a).
# Each count is the median over every logged line, so a spike while the
# probe was being moved does not end up in the calibration.
#
# Refuses (exit 1) rather than print a calibration the firmware would turn
# into wrong percentages: fewer than 3 readings, a probe at a rail
# (unplugged or shorted), or air and water less than 200 counts apart
# (fw_common::soil::MIN_SPAN: the probe was not really in water).
#
# Exit: 0 printed, 1 a probe cannot be calibrated, 2 usage.
set -euo pipefail

usage() { sed -n '2,18p' "$0" >&2; exit 2; }

# Same limits as fw-common/src/soil.rs; a calibration it would reject is no use.
ADC_MAX=4095 RAIL_MARGIN=40 MIN_SPAN=200 MIN_LINES=3 MAX_PROBES=7

air="" water=""
probes=()
while [ $# -gt 0 ]; do
    case "$1" in
        --air) air="${2:-}"; shift 2 ;;
        --water) water="${2:-}"; shift 2 ;;
        -h|--help) usage ;;
        -*) usage ;;
        *) probes+=("$1"); shift ;;
    esac
done
[ -f "$air" ] && [ -f "$water" ] && [ ${#probes[@]} -gt 0 ] || usage
[ ${#probes[@]} -le $MAX_PROBES ] || { echo "at most $MAX_PROBES probes per board" >&2; exit 2; }

# median_of <log> <pin> -> "<median> <readings>", "0 0" if the pin never read.
median_of() {
    awk -v pin="$2" '
        { gsub(/\033\[[0-9;]*m/, "") }
        index($0, "raw medians gpio0..6: [") {
            s = substr($0, index($0, "[") + 1); sub(/\].*/, "", s)
            n = split(s, f, /, */)
            if (pin + 1 <= n && f[pin + 1] ~ /^Some\([0-9]+\)$/) { gsub(/[^0-9]/, "", f[pin + 1]); print f[pin + 1] }
        }' "$1" | sort -n | awk '
        { a[NR] = $1 }
        END {
            if (NR == 0) { print "0 0"; exit }
            m = (NR % 2) ? a[(NR + 1) / 2] : int((a[NR / 2] + a[NR / 2 + 1]) / 2)
            print m, NR
        }'
}

seen_ids=" " seen_pins=" " list="" bad=0
for p in "${probes[@]}"; do
    [[ "$p" =~ ^([0-9]+)@([0-9]+)$ ]] || { echo "$p: want sensor@gpio, e.g. 1@0" >&2; exit 2; }
    id="${BASH_REMATCH[1]}" pin="${BASH_REMATCH[2]}"
    [ "$pin" -lt $MAX_PROBES ] || { echo "$p: GPIO$pin is not on ADC1 (GPIO0-6)" >&2; exit 2; }
    case "$seen_ids" in *" $id "*) echo "$p: sensor $id listed twice" >&2; exit 2 ;; esac
    case "$seen_pins" in *" $pin "*) echo "$p: GPIO$pin listed twice" >&2; exit 2 ;; esac
    seen_ids+="$id " seen_pins+="$pin "

    read -r dry n_air <<<"$(median_of "$air" "$pin")"
    read -r wet n_water <<<"$(median_of "$water" "$pin")"
    why=""
    if [ "$n_air" -lt $MIN_LINES ] || [ "$n_water" -lt $MIN_LINES ]; then
        why="only $n_air air / $n_water water readings (need $MIN_LINES each); log longer"
    elif [ "$dry" -le $RAIL_MARGIN ] || [ "$dry" -ge $((ADC_MAX - RAIL_MARGIN)) ] \
      || [ "$wet" -le $RAIL_MARGIN ] || [ "$wet" -ge $((ADC_MAX - RAIL_MARGIN)) ]; then
        why="reads at a rail (dry $dry, wet $wet): probe unplugged or shorted"
    elif [ $((dry - wet)) -lt $MIN_SPAN ]; then
        why="air $dry and water $wet are under $MIN_SPAN apart: was it in water, and is it the right GPIO?"
    fi
    if [ -n "$why" ]; then
        echo "sensor $id on GPIO$pin: $why" >&2; bad=1
    else
        printf 'sensor %-3s GPIO%s  air %4s  water %4s  (%s/%s readings)\n' "$id" "$pin" "$dry" "$wet" "$n_air" "$n_water" >&2
        list+="${list:+,}$id@$pin:$dry:$wet"
    fi
done

[ "$bad" -eq 0 ] || exit 1
echo "TENDRIX_PROBES=$list"
