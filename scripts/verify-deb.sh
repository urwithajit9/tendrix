#!/usr/bin/env bash
# Checks what the .deb actually contains.
#
# This exists because the failure it catches is silent. cargo-deb discovers
# systemd units by name, so a single `systemd-units` entry found none of ours
# and produced a package with six binaries and nothing to run them — with a
# warning, on a line nobody reads, and an exit code of zero. The metadata
# tests in crates/hub-common/tests/packaging.rs check the *intent*; this
# checks the artefact.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
target_dir="${root}/target${DEB_TARGET:+/$DEB_TARGET}/debian"

deb="$(ls -t "${target_dir}"/*.deb 2>/dev/null | head -1 || true)"
if [ -z "$deb" ]; then
    echo "no .deb in ${target_dir}; run 'make deb' first" >&2
    exit 1
fi
echo "checking $(basename "$deb")"

contents="$(dpkg -c "$deb")"
missing=0

want() {
    if ! grep -qF " ./$1" <<<"$contents"; then
        echo "  MISSING: $1" >&2
        missing=1
    fi
}

for binary in tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api trowel; do
    want "usr/bin/${binary}"
done
# The units are the half that went missing silently.
for unit in tendrix-vein tendrix-heartwood tendrix-cambium tendrix-rings tendrix-api; do
    want "usr/lib/systemd/system/${unit}.service"
done
want "etc/tendrix/site.toml.example"
want "etc/tendrix/heartwood.toml.example"

# Nothing generated on a hub may be baked into a package built on someone
# else's machine — the same rule `trowel bundle` follows, for the same reason.
if grep -qE '\./(etc/tendrix/(site|heartwood)\.toml$|var/lib/tendrix/.*(key|token|\.db))' <<<"$contents"; then
    echo "  LEAK: the package contains generated or secret state" >&2
    missing=1
fi

# The maintainer scripts have to survive cargo-deb's #DEBHELPER# splice: our
# half creates the users the units name, its half enables them.
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT
dpkg -e "$deb" "$scratch"
for needle in "add_service_user tendrix-heartwood" "deb-systemd-helper"; do
    if ! grep -qF "$needle" "$scratch/postinst"; then
        echo "  MISSING from postinst: $needle" >&2
        missing=1
    fi
done

if [ "$missing" -ne 0 ]; then
    echo "the package is incomplete" >&2
    exit 1
fi
echo "  ok: $(grep -c '^-' <<<"$contents") files, units and maintainer scripts present"
