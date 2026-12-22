# Tendrix — the commands CI runs, so a developer can run the same ones.
#
# Nothing here is a wrapper for its own sake: every target is either in the CI
# workflow or needed to reproduce something CI does.

CARGO ?= cargo
# A Grove Hub is a Compute Module 5 (HW-040), with a Pi 5 + NVMe as the
# pilot; NFR-001's budget is measured on a CM5 with 4 GB. Both are aarch64,
# as is a 64-bit Pi 4 — useful for checking that the package installs and
# runs, but not for recording NFR numbers against (the private prototype-parts notes).
DEB_TARGET ?= aarch64-unknown-linux-gnu

.DEFAULT_GOAL := help

.PHONY: help
help: ## Show this help
	@grep -hE '^[a-zA-Z_-]+:.*?## ' $(MAKEFILE_LIST) \
	  | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2}'

# --- the checks CI runs ----------------------------------------------------

.PHONY: fmt
fmt: ## Format everything
	$(CARGO) fmt --all

.PHONY: lint
lint: ## Clippy, on both feature sets
	$(CARGO) fmt --all -- --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	# Not optional: a test behind `#![cfg(feature = "…")]` compiles to an
	# empty binary and reports success when its feature is off
	# (DEVELOPMENT.md finding 14).
	$(CARGO) clippy --workspace --all-targets --all-features -- -D warnings

.PHONY: test
test: ## The unit and integration tests
	$(CARGO) test --workspace
	$(CARGO) test --workspace --all-features

.PHONY: deny
deny: ## Licences, advisories and sources
	$(CARGO) deny check

.PHONY: check
check: lint test deny ## Everything a push should pass

# --- end to end ------------------------------------------------------------

.PHONY: e2e
e2e: ## The end-to-end suite: a whole hub, real broker, simulated hardware
	# The chaos test runs the real binaries, so they have to exist first.
	$(CARGO) build --workspace
	# SAF-001 against a real broker, not just the model.
	$(CARGO) test -p tendrix-vein --test enforcement
	# A whole hub against simulated devices, including the local API path.
	$(CARGO) test -p tendrix-devsim --test hub
	# And the one that kills things: real processes, real SIGKILL, real time.
	$(CARGO) test -p tendrix-devsim --test chaos -- --ignored --nocapture

.PHONY: dev
dev: ## Run a hub locally against simulated devices (Ctrl-C to stop)
	$(CARGO) build --workspace
	./scripts/dev.sh

# --- packaging -------------------------------------------------------------

.PHONY: deb
deb: ## Build the .deb for this machine and check what is in it
	$(CARGO) build --release --workspace
	$(CARGO) deb -p tendrix-hub --no-build --no-strip
	./scripts/verify-deb.sh

.PHONY: deb-arm64
deb-arm64: ## Build the .deb for a Raspberry Pi (aarch64)
	# `cross` rather than a host toolchain: it brings its own linker and C
	# runtime in a container, so the result does not depend on what happens
	# to be installed here (or on a CI runner).
	cross build --release --workspace --target $(DEB_TARGET)
	$(CARGO) deb -p tendrix-hub --no-build --no-strip --target $(DEB_TARGET)
	DEB_TARGET=$(DEB_TARGET) ./scripts/verify-deb.sh

# --- housekeeping ----------------------------------------------------------

.PHONY: terrarium
terrarium: ## Run every simulator scenario and write the report
	$(CARGO) run --release -p tendrix-terrarium -- --out terrarium-out

.PHONY: clean
clean: ## Remove build output
	$(CARGO) clean

# --- Canopy (Phase 3) ------------------------------------------------------

CANOPY := docker compose -f infra/canopy/docker-compose.yml

.PHONY: canopy-dev
canopy-dev: ## Bring the Canopy stack up locally, with the demo site (CLD-008)
	./scripts/canopy-env.sh
	$(CANOPY) up -d --build --wait --wait-timeout 420
	$(CANOPY) exec -T canopy-api canopy-api seed-demo
	$(CANOPY) ps

.PHONY: canopy-test-db
canopy-test-db: ## Print the export line for the canopy-db tests' database
	@./scripts/canopy-test-db.sh

.PHONY: canopy-check
canopy-check: ## Build the stack and prove every container comes up healthy
	./scripts/canopy-smoke-test.sh

.PHONY: canopy-backup
canopy-backup: ## Take an encrypted database + CA backup now (the service also does it daily)
	$(CANOPY) run --rm --no-deps backup backup.sh once

.PHONY: canopy-restore-test
canopy-restore-test: ## Restore the newest backup into a throwaway database and check it
	$(CANOPY) run --rm backup restore-test.sh

.PHONY: canopy-monitoring
canopy-monitoring: ## Start Prometheus + Grafana (127.0.0.1:$GRAFANA_PORT)
	$(CANOPY) up -d --wait postgres
	$(CANOPY) exec -T postgres sh -c 'psql -q -v ON_ERROR_STOP=1 -U "$$POSTGRES_USER" -d "$$POSTGRES_DB" -f /grafana-role.sql'
	$(CANOPY) --profile monitoring up -d --wait prometheus grafana

.PHONY: canopy-logs
canopy-logs: ## Follow the Canopy logs
	$(CANOPY) logs -f

.PHONY: canopy-down
canopy-down: ## Stop the Canopy stack (keeps the database)
	$(CANOPY) down
