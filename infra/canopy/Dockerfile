# One image, three binaries (spec 07 §7.1).
#
# `canopy-api`, `canopy-ingest` and `canopy-workers` share a workspace and
# almost all of their dependencies, so building them separately would compile
# tokio and axum three times for no benefit. Compose runs the same image three
# times with a different command.

# The workspace's MSRV, so the image and `rust-version` in Cargo.toml are one
# number rather than two that drift. Both were 1.80 until this task, which is
# a version that has not been able to build the lockfile for some time — see
# DEVELOPMENT.md finding 50, and the `msrv` job in CI that now checks it.
FROM rust:1.90-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release \
    -p tendrix-canopy-api \
    -p tendrix-canopy-ingest \
    -p tendrix-canopy-workers

FROM debian:bookworm-slim AS runtime
# TLS roots for Open-Meteo (CLD-004) and the push services (CLD-005).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# Nothing in Canopy needs root, and a container that runs as root is one
# escape away from being root on the VPS (the same reasoning as SEC-006 on
# the hub).
RUN useradd --system --no-create-home --shell /usr/sbin/nologin --uid 10001 canopy
COPY --from=build \
    /src/target/release/canopy-api \
    /src/target/release/canopy-ingest \
    /src/target/release/canopy-workers \
    /usr/local/bin/
# The CA volume (CLD-002). Docker copies a fresh named volume's ownership
# from the image's directory, so creating it here is what lets canopy-api
# write to it as a non-root user — otherwise the volume arrives owned by
# root and `ca-init` cannot write a byte.
RUN mkdir -p /canopy-ca && chown canopy:canopy /canopy-ca
USER canopy
