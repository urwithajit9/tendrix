#!/usr/bin/env bash
# Flash an ESP32-C6 on the Pi's USB, and put the last good image back if the
# new one does not come up (plan §2 "Firmware updates", §7; drill 8).
#
#   flash-device.sh --device stem-a --port /dev/serial/by-id/usb-Espressif_... fw-stem.elf
#   flash-device.sh --dry-run --device stem-a --port ... fw-stem.elf
#
# Run on the Pi, as a user in the dialout group. Use the /dev/serial/by-id/
# path, never /dev/ttyACM0: the ACM numbers swap between boots, and flashing
# the sensor image onto the Stem is exactly the mistake to make impossible.
#
# The post-flash check resets the board and reads its serial log for
# FLASH_CHECK_S seconds (default 20), looking for FLASH_READY_MARKER (default
# "tendrix: ready"). The firmware must print that line, as plain text, once
# it is connected to Vein.
#
# Per device, $TENDRIX_FW_DIR/<device>/last-good.elf (default
# /var/lib/tendrix-site/firmware) is the image that last passed the check.
# It is replaced only after a new image passes.
#
# Exit 0 flashed and checked; 1 new image failed, last-good flashed back and
# checked; 2 usage; 3 failed and nothing good is running (the board's outputs
# are off by hardware default, so the valves are closed: reflash by hand).
set -euo pipefail

fw_dir="${TENDRIX_FW_DIR:-/var/lib/tendrix-site/firmware}"
marker="${FLASH_READY_MARKER:-tendrix: ready}"
check_s="${FLASH_CHECK_S:-20}"

usage() { echo "usage: $0 [--dry-run] --device <name> --port <serial port> <image.elf>" >&2; exit 2; }

device=""; port=""; image=""; dry=0
while [ $# -gt 0 ]; do
    case "$1" in
        --device) device="${2:-}"; shift 2 || usage ;;
        --port) port="${2:-}"; shift 2 || usage ;;
        --dry-run) dry=1; shift ;;
        -h|--help) usage ;;
        -*) usage ;;
        *) [ -z "$image" ] || usage; image="$1"; shift ;;
    esac
done
[ -n "$device" ] && [ -n "$port" ] && [ -n "$image" ] || usage
[[ "$device" =~ ^[A-Za-z0-9-]+$ ]] || { echo "device name must be letters, digits and dashes" >&2; exit 2; }
[ -f "$image" ] || { echo "no such image: $image" >&2; exit 2; }
[ -e "$port" ] || { echo "no such port: $port (is the board plugged in?)" >&2; exit 2; }

dir="$fw_dir/$device"
good="$dir/last-good.elf"

# shortcut: espflash 3.x flags, not yet run against a real board; confirm in drill 8.
flash() { espflash flash --chip esp32c6 --port "$port" "$1"; }
check() {
    local out
    out="$(timeout "$check_s" espflash monitor --chip esp32c6 --port "$port" --non-interactive </dev/null 2>&1)" || true
    # A here-string, not `| grep -q` (unsound under pipefail).
    grep -qF -- "$marker" <<<"$out"
}
flash_and_check() { flash "$1" && check; }

if [ "$dry" -eq 1 ]; then
    echo "would: flash $image ($(sha256sum <"$image" | cut -c1-16)) to $device on $port"
    echo "would: wait ${check_s}s for \"$marker\""
    if [ -f "$good" ]; then
        echo "would: on failure, flash back $good"
    else
        echo "would: on failure, have nothing to flash back (no last-good for $device yet)"
    fi
    exit 0
fi

mkdir -p "$dir"
# One flash per device at a time.
exec 9>"$dir/.lock"
flock -n 9 || { echo "$device is being flashed by another process" >&2; exit 2; }

if flash_and_check "$image"; then
    cp -- "$image" "$dir/.last-good.tmp"
    mv -f -- "$dir/.last-good.tmp" "$good"
    echo "$device: flashed and checked; $image is now last-good"
    exit 0
fi

echo "$device: $image failed the post-flash check" >&2
if [ ! -f "$good" ]; then
    echo "$device: no last-good image to flash back" >&2
    exit 3
fi
if flash_and_check "$good"; then
    echo "$device: last-good flashed back and running" >&2
    exit 1
fi
echo "$device: last-good ALSO failed; the board is not running Tendrix" >&2
exit 3
