#!/usr/bin/env bash
# Runs a whole hub on this machine, against nothing but a temp directory.
#
# Everything lives under target/dev, on ports nobody else is using, so this
# never touches /etc/tendrix, never collides with a Mosquitto already on
# 1883, and can be deleted with `rm -rf target/dev`.
#
# The one wrinkle is AppArmor. Debian and Ubuntu confine /usr/sbin/mosquitto
# to /etc/mosquitto, so a broker configured anywhere else cannot read its own
# config file (DEVELOPMENT.md finding 22). AppArmor attaches profiles by
# executable path, so this runs a *copy* — the same trick the Vein tests use.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dev="${root}/target/dev"
bin="${root}/target/debug"

free_port() { python3 -c 'import socket;s=socket.socket();s.bind(("127.0.0.1",0));print(s.getsockname()[1]);s.close()'; }

MQTT_PORT="${TENDRIX_MQTT_PORT:-$(free_port)}"
DEVICE_PORT="${TENDRIX_DEVICE_PORT:-$(free_port)}"
API_PORT="${TENDRIX_API_PORT:-$(free_port)}"

mkdir -p "${dev}/etc" "${dev}/var" "${dev}/broker/etc" "${dev}/broker/var" "${dev}/bin"

if [ ! -f "${dev}/etc/site.toml" ]; then
    sed 's/^site_id = .*/site_id = "dev"/' \
        "${root}/packaging/config/site.toml.example" > "${dev}/etc/site.toml"
    echo "wrote ${dev}/etc/site.toml"
fi
if [ ! -f "${dev}/etc/heartwood.toml" ]; then
    cp "${root}/packaging/config/heartwood.toml.example" "${dev}/etc/heartwood.toml"
    echo "wrote ${dev}/etc/heartwood.toml"
fi

# The unconfined copy. If the packaged binary is somewhere else, PATH is
# trusted instead and the broker may or may not be confined.
for candidate in /usr/sbin/mosquitto /usr/bin/mosquitto; do
    if [ -x "$candidate" ]; then
        cp -f "$candidate" "${dev}/bin/mosquitto"
        chmod 755 "${dev}/bin/mosquitto"
        break
    fi
done
export PATH="${dev}/bin:${PATH}"

export TENDRIX_ETC="${dev}/etc"
export TENDRIX_VAR="${dev}/var"
export TENDRIX_BROKER_ETC="${dev}/broker/etc"
export TENDRIX_BROKER_VAR="${dev}/broker/var"
export TENDRIX_MQTT_PORT="${MQTT_PORT}"
export TENDRIX_DEVICE_PORT="${DEVICE_PORT}"
export TENDRIX_DEVICE_BIND="127.0.0.1"
export TENDRIX_API_PORT="${API_PORT}"
export RUST_LOG="${RUST_LOG:-info}"

pids=()
cleanup() {
    echo
    echo "stopping"
    # Reverse order, so the broker goes last and the services can say goodbye.
    for (( i=${#pids[@]}-1 ; i>=0 ; i-- )); do
        kill "${pids[i]}" 2>/dev/null || true
    done
    wait 2>/dev/null || true
}
trap cleanup EXIT INT TERM

start() {
    local name="$1"
    "${bin}/${name}" &
    pids+=($!)
    echo "  ${name} (pid $!)"
}

echo "a Tendrix hub, in ${dev}"
echo "  broker   127.0.0.1:${MQTT_PORT} (devices on ${DEVICE_PORT})"
echo "  API      https://127.0.0.1:${API_PORT}/local/v1"
echo

start tendrix-vein
# Vein signals readiness only once Mosquitto is accepting connections, but
# this script is not systemd, so it waits the crude way.
sleep 2

# The broker refuses anonymous clients (PRO-033). On a real hub systemd hands
# each service its token with LoadCredential; here the script does that job,
# reading the files Vein just wrote.
tokens="${TENDRIX_VAR}/vein/tokens"
start_with_token() {
    local name="$1" user="$2"
    if [ -r "${tokens}/${user}" ]; then
        TENDRIX_MQTT_TOKEN="$(cat "${tokens}/${user}")" "${bin}/${name}" &
    else
        echo "  (no token for ${user}; ${name} will be refused by the broker)" >&2
        "${bin}/${name}" &
    fi
    pids+=($!)
    echo "  ${name} (pid $!)"
}

# The second name is the broker principal, not the Unix user: Vein names the
# token files after the ACL principal, and they are different names for the
# same service.
start_with_token tendrix-heartwood heartwood
start_with_token tendrix-cambium   cambium
start_with_token tendrix-rings     rings
start_with_token tendrix-api       hub-api

cat <<EOF

  trowel:  TENDRIX_ETC=${TENDRIX_ETC} TENDRIX_VAR=${TENDRIX_VAR} \\
           TENDRIX_MQTT_PORT=${MQTT_PORT} ${bin}/trowel status
           (trowel finds its own token under ${TENDRIX_VAR}/vein/tokens)
  pair:    ... ${bin}/trowel pair

Ctrl-C to stop.
EOF

wait
