#!/usr/bin/env bash
# Issues the site's device CA, Vein's server certificate and one client
# certificate per board (HUB-030). Run on the development machine, once per
# site; re-run to add a board. Nothing already issued is replaced: a new CA
# would silently untrust every board in the house.
#
#   make-certs.sh --out ~/tendrix-site-1/certs --hub-ip 192.168.1.10 stem-a sensor-a spare-a
#
# Writes
#   <out>/ca.pem, ca.key          the site CA. Keep ca.key off the hub.
#   <out>/hub/                    tendrix-device-ca.pem, vein.pem, vein.key
#                                 → /etc/mosquitto/ca_certificates/ and
#                                   /etc/mosquitto/certs/ on the Pi (RUNBOOK)
#   <out>/devices/<id>/           ca.pem, cert.pem, key.pem
#                                 → tendrix-firmware/fw-idf/secrets/<id>/
#
# The device certificate's CN is the device id: Mosquitto uses it as the
# username, and Vein's ACL lets a board use only dev/<that id>/… (PRO-031).
#
# Exit: 0 done, 1 openssl failed, 2 usage.
set -euo pipefail

usage() { sed -n '2,20p' "$0" >&2; exit 2; }

out="" hub_ip="" hub_name="tendrix-hub"
devices=()
while [ $# -gt 0 ]; do
    case "$1" in
        --out) out="${2:-}"; shift 2 ;;
        --hub-ip) hub_ip="${2:-}"; shift 2 ;;
        --hub-name) hub_name="${2:-}"; shift 2 ;;
        -h|--help) usage ;;
        -*) echo "unknown option $1" >&2; usage ;;
        *) devices+=("$1"); shift ;;
    esac
done
[ -n "$out" ] && [ -n "$hub_ip" ] && [ "${#devices[@]}" -gt 0 ] || usage
for d in "${devices[@]}"; do
    # The id becomes an MQTT topic level: no separators, wildcards or spaces
    # (hub_common::topics refuses the same).
    [[ "$d" =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]] || { echo "bad device id: $d" >&2; exit 2; }
done

umask 077
mkdir -p "$out/hub" "$out/devices"
days=3650 # ten years: nobody on site can renew a certificate

if [ ! -s "$out/ca.key" ]; then
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
        -keyout "$out/ca.key" -out "$out/ca.pem" -days "$days" \
        -subj "/CN=Tendrix device CA $(date +%Y%m%d)" \
        -addext basicConstraints=critical,CA:TRUE,pathlen:0 \
        -addext keyUsage=critical,keyCertSign,cRLSign 2>/dev/null
    echo "new site CA: $out/ca.pem"
fi

# issue <dir> <CN> <extendedKeyUsage> [subjectAltName]
issue() {
    local dir="$1" cn="$2" eku="$3" san="${4:-}"
    local ext="$dir/ext.cnf"
    {
        echo "basicConstraints=critical,CA:FALSE"
        echo "keyUsage=critical,digitalSignature"
        echo "extendedKeyUsage=$eku"
        [ -z "$san" ] || echo "subjectAltName=$san"
    } >"$ext"
    openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
        -keyout "$dir/key.tmp" -out "$dir/csr.tmp" -subj "/CN=$cn" 2>/dev/null
    openssl x509 -req -in "$dir/csr.tmp" -CA "$out/ca.pem" -CAkey "$out/ca.key" \
        -CAcreateserial -days "$days" -extfile "$ext" -out "$dir/cert.tmp" 2>/dev/null
    rm -f "$dir/csr.tmp" "$ext"
}

if [ ! -s "$out/hub/vein.pem" ]; then
    issue "$out/hub" "$hub_name" serverAuth "IP:$hub_ip,DNS:$hub_name,DNS:$hub_name.local"
    mv "$out/hub/key.tmp" "$out/hub/vein.key"
    mv "$out/hub/cert.tmp" "$out/hub/vein.pem"
    echo "hub: $out/hub/vein.pem for $hub_ip"
fi
cp "$out/ca.pem" "$out/hub/tendrix-device-ca.pem"

for d in "${devices[@]}"; do
    dir="$out/devices/$d"
    if [ -s "$dir/cert.pem" ]; then
        echo "$d: already issued, kept"
        continue
    fi
    mkdir -p "$dir"
    issue "$dir" "$d" clientAuth
    mv "$dir/key.tmp" "$dir/key.pem"
    mv "$dir/cert.tmp" "$dir/cert.pem"
    cp "$out/ca.pem" "$dir/ca.pem"
    echo "$d: $dir"
done
