//! The Canopy Compose stack (P3-T01, spec 07 §7.1, CLD-001, CLD-006, CLD-008).
//!
//! `infra/canopy/docker-compose.yml` is the deployment. It runs in exactly one
//! place — a VPS nobody is watching — and the failure modes are quiet ones: a
//! service with no healthcheck that is dead but "up", a database published to
//! the internet because a port mapping was copied from a laptop, a password
//! with a default in it so every Canopy ever deployed shares one.
//!
//! None of that shows up in any other test, and finding 46 is what happens
//! when deployment configuration is only checked by deploying. So it is
//! checked here, against the three documents that specify it: spec 07 §7.1 for
//! which services exist, CLD-006 for health and metrics, CLD-001 for "one
//! command plus an `.env` file".
//!
//! Nothing here starts Docker. Reading the file proves the file is right;
//! `scripts/canopy-smoke-test.sh` proves the stack it describes comes up, and
//! the two catch different things.

#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use saphyr::{LoadableYamlNode, Yaml};

/// Spec 07 §7.1, restricted to what exists at P3-T01.
///
/// `console` (a static React build, Phase 4) is in the spec's table and not
/// here: a container for software nobody has written is a container nobody
/// has run. `prometheus` and `grafana` are the optional `monitoring` profile
/// (P3-T11).
const SERVICES: &[&str] = &[
    "backup",
    "caddy",
    "canopy-api",
    "canopy-ingest",
    "canopy-workers",
    "emqx",
    "grafana",
    "postgres",
    "prometheus",
];

/// The three Tendrix binaries. CLD-006 asks each of them for a Prometheus
/// endpoint, and they are the ones built from this repository rather than
/// pulled from a registry.
const RUST_SERVICES: &[&str] = &["canopy-api", "canopy-ingest", "canopy-workers"];

/// What a VPS may expose, as `service -> container ports`.
///
/// Everything else talks over the Compose network. This is the list that stops
/// `5432:5432` — convenient on a laptop, a database on the public internet on
/// a VPS — from arriving in a diff nobody reads closely.
const PUBLISHED: &[(&str, &[&str])] = &[
    // HTTP for the ACME challenge and the redirect, HTTPS for the API and Console.
    ("caddy", &["80", "443"]),
    // The device listener (mTLS, CLD-002). The 1883 plaintext listener and the
    // 18083 dashboard stay inside.
    ("emqx", &["8883"]),
    // Grafana, bound to 127.0.0.1 in the compose file (reach it by SSH tunnel).
    ("grafana", &["3000"]),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate is two levels below the repository root")
        .to_path_buf()
}

fn infra(file: &str) -> PathBuf {
    repo_root().join("infra/canopy").join(file)
}

fn read(file: &str) -> String {
    let path = infra(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A key lookup that answers "absent" instead of panicking, because absence is
/// what most of these tests are looking for.
///
/// It follows YAML merge keys. The compose file uses one anchor for what the
/// three Rust services have in common, so `canopy-api`'s `image` is really
/// `<<`'s `image` — and a test that could not see through that would be
/// checking the anchor's name rather than the deployment. A directly present
/// key wins over a merged one, which is what `<<` means and what Compose does.
fn get<'a>(y: &'a Yaml<'a>, key: &str) -> Option<&'a Yaml<'a>> {
    let mapping = y.as_mapping()?;
    let direct = mapping
        .iter()
        .find(|(k, _)| k.as_str() == Some(key))
        .map(|(_, v)| v);
    if direct.is_some() {
        return direct;
    }
    mapping
        .iter()
        .find(|(k, _)| k.as_str() == Some("<<"))
        .and_then(|(_, merged)| get(merged, key))
}

fn service_names(doc: &Yaml) -> Vec<String> {
    get(doc, "services")
        .and_then(|s| s.as_mapping())
        .expect("the compose file has a `services` mapping")
        .keys()
        .filter_map(|k| k.as_str().map(str::to_owned))
        .collect()
}

/// `${VAR}`, `${VAR:-default}` and `$VAR` as Compose expands them.
fn interpolated(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != '$' {
            i += 1;
            continue;
        }
        // `$$` is an escaped dollar, not a variable.
        if bytes.get(i + 1) == Some(&'$') {
            i += 2;
            continue;
        }
        let braced = bytes.get(i + 1) == Some(&'{');
        let mut j = i + if braced { 2 } else { 1 };
        let start = j;
        while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == '_') {
            j += 1;
        }
        if j > start {
            found.insert(bytes[start..j].iter().collect());
        }
        i = if braced {
            // Skip to the closing brace so a `:-default` is not read as a name.
            bytes[j..]
                .iter()
                .position(|c| *c == '}')
                .map_or(bytes.len(), |p| j + p + 1)
        } else {
            j.max(i + 1)
        };
    }
    found
}

/// What counts as a secret, by the name alone. Crude, and that is the point:
/// it has to classify a variable nobody has thought about yet.
fn is_secret_name(name: &str) -> bool {
    ["PASSWORD", "PASSPHRASE", "SECRET", "KEY", "COOKIE", "TOKEN"]
        .iter()
        .any(|needle| name.contains(needle))
}

fn declared_in_env_example() -> BTreeSet<String> {
    read(".env.example")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('=').map(|(k, _)| k.trim().to_owned()))
        .collect()
}

fn compose_doc(text: &str) -> Vec<Yaml<'_>> {
    Yaml::load_from_str(text).expect("the compose file is valid YAML")
}

// --- spec 07 §7.1: which services exist ------------------------------------

#[test]
fn every_service_the_spec_names_for_this_phase_is_in_the_file() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let present: BTreeSet<String> = service_names(&docs[0]).into_iter().collect();

    for want in SERVICES {
        assert!(
            present.contains(*want),
            "spec 07 §7.1 names `{want}`, and the compose file has {present:?}"
        );
    }
}

/// And nothing else. A service that is in the stack but not in the spec is
/// either an undocumented dependency or a leftover, and both are worth a
/// deliberate decision rather than a silent one.
#[test]
fn the_file_contains_no_service_the_spec_does_not_name() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let expected: BTreeSet<&str> = SERVICES.iter().copied().collect();

    for name in service_names(&docs[0]) {
        assert!(
            expected.contains(name.as_str()),
            "`{name}` is in the stack but not in spec 07 §7.1 — add it to the \
             spec table and to SERVICES here, or take it out"
        );
    }
}

// --- CLD-006: health ------------------------------------------------------

#[test]
fn every_container_has_a_healthcheck() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in service_names(&docs[0]) {
        let svc = get(services, &name).expect("named service");
        let hc = get(svc, "healthcheck").unwrap_or_else(|| {
            panic!(
                "`{name}` has no healthcheck — CLD-006 says `docker compose ps` \
                 shows healthy, and a container with no check is always healthy"
            )
        });
        assert!(
            get(hc, "test").is_some(),
            "`{name}`'s healthcheck has no `test`"
        );
    }
}

/// A dependency that is merely *started* is not a dependency. `canopy-api`
/// connecting to a PostgreSQL that is still replaying WAL is the classic
/// first-boot crash loop, and it looks like a code fault.
#[test]
fn services_wait_for_what_they_depend_on_to_be_healthy() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in service_names(&docs[0]) {
        let svc = get(services, &name).expect("named service");
        let Some(deps) = get(svc, "depends_on") else {
            continue;
        };
        let deps = deps.as_mapping().unwrap_or_else(|| {
            panic!("`{name}`'s depends_on must be the long form with conditions")
        });
        for (dep, spec) in deps.iter() {
            let dep = dep.as_str().unwrap_or("?");
            let condition = get(spec, "condition").and_then(|c| c.as_str());
            assert_eq!(
                condition,
                Some("service_healthy"),
                "`{name}` depends on `{dep}` without waiting for it to be healthy"
            );
        }
    }
}

#[test]
fn the_rust_services_wait_for_the_database() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in RUST_SERVICES {
        let svc = get(services, name).expect("a Rust service");
        let deps: Vec<String> = get(svc, "depends_on")
            .and_then(|d| d.as_mapping())
            .map(|m| {
                m.keys()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            deps.iter().any(|d| d == "postgres"),
            "`{name}` does not depend on postgres, and all three hold data (spec 07 §7.3)"
        );
    }
}

// --- CLD-006: metrics -----------------------------------------------------

/// Each Rust service is told where to serve `/healthz` and `/metrics`. The
/// endpoints themselves are `tests/admin.rs`; this is the half that says the
/// deployment actually asks for them.
#[test]
fn every_rust_service_is_given_an_admin_address() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in RUST_SERVICES {
        let svc = get(services, name).expect("a Rust service");
        let env = get(svc, "environment")
            .and_then(|e| e.as_mapping())
            .unwrap_or_else(|| panic!("`{name}` has no environment mapping"));
        let keys: Vec<&str> = env.keys().filter_map(|k| k.as_str()).collect();
        assert!(
            keys.contains(&"CANOPY_ADMIN_ADDR"),
            "`{name}` is not told where to serve /healthz and /metrics (CLD-006); it has {keys:?}"
        );
    }
}

// --- CLD-001: one command plus an .env file -------------------------------

/// The failure this prevents: Compose expands an undeclared variable to the
/// empty string and says nothing. An empty `POSTGRES_PASSWORD` is a database
/// that trusts everyone; an empty `CANOPY_SITE_ADDRESS` is a Caddy that serves
/// nothing. Both come up "healthy".
#[test]
fn every_variable_the_stack_interpolates_is_in_env_example() {
    let declared = declared_in_env_example();
    let mut used = interpolated(&read("docker-compose.yml"));
    used.extend(interpolated(&read("Caddyfile")));

    let missing: Vec<&String> = used.difference(&declared).collect();
    assert!(
        missing.is_empty(),
        "these are interpolated but not in .env.example: {missing:?}"
    );
}

/// And the other direction, which is the one that rots: a variable left in
/// `.env.example` after the service that read it was renamed. An owner sets it
/// on a fresh VPS, nothing reads it, and the setting they think they made is
/// not in effect.
#[test]
fn every_variable_in_env_example_is_used_by_the_stack() {
    let declared = declared_in_env_example();
    let mut used = interpolated(&read("docker-compose.yml"));
    used.extend(interpolated(&read("Caddyfile")));

    let unused: Vec<&String> = declared.difference(&used).collect();
    assert!(
        unused.is_empty(),
        "these are in .env.example but nothing interpolates them: {unused:?}"
    );
}

/// A secret with a default is a secret everyone has. The owner must be made to
/// choose, and Compose's `${VAR:?message}` form is how it is refused.
#[test]
fn no_secret_has_a_default_value() {
    let text = read("docker-compose.yml");
    for (n, line) in text.lines().enumerate() {
        for name in interpolated(line) {
            let is_secret = is_secret_name(&name);
            if !is_secret {
                continue;
            }
            assert!(
                !line.contains(&format!("${{{name}:-")),
                "line {}: `{name}` has a default value — every Canopy deployed \
                 from this file would share it",
                n + 1
            );
        }
    }
}

/// `.env.example` is a template that is copied to `.env`. If it contains a
/// usable password, somebody will deploy with it.
#[test]
fn env_example_holds_no_real_secret() {
    for line in read(".env.example").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !is_secret_name(key) {
            continue;
        }
        assert!(
            value.trim().is_empty(),
            "`{key}` has a value in .env.example; leave it empty so a deployment \
             that forgets to set it fails instead of using this one"
        );
    }
}

// --- deployment hygiene ---------------------------------------------------

#[test]
fn only_the_ports_a_vps_should_expose_are_published() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in service_names(&docs[0]) {
        let svc = get(services, &name).expect("named service");
        let published: Vec<String> = get(svc, "ports")
            .and_then(|p| p.as_sequence())
            .map(|seq| {
                seq.iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();

        let allowed: &[&str] = PUBLISHED
            .iter()
            .find(|(s, _)| *s == name)
            .map_or(&[], |(_, ports)| *ports);

        if published.is_empty() {
            continue;
        }
        assert!(
            !allowed.is_empty(),
            "`{name}` publishes {published:?} to the host; nothing but Caddy and \
             the device listener should be reachable from outside the VPS"
        );
        for mapping in &published {
            let container = mapping.rsplit(':').next().unwrap_or(mapping);
            assert!(
                allowed.contains(&container),
                "`{name}` publishes container port {container}, which is not in PUBLISHED"
            );
        }
    }
}

/// `latest` means the stack is whatever the registry served on the day it was
/// pulled, and two VPSs deployed a week apart run different software.
#[test]
fn every_image_is_pinned_to_a_version() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in service_names(&docs[0]) {
        let svc = get(services, &name).expect("named service");
        let Some(image) = get(svc, "image").and_then(|i| i.as_str()) else {
            // Built from this repository rather than pulled.
            assert!(
                get(svc, "build").is_some(),
                "`{name}` has neither an image nor a build"
            );
            continue;
        };
        let tag = image.rsplit_once(':').map(|(_, t)| t);
        assert!(
            tag.is_some() && tag != Some("latest"),
            "`{name}` uses `{image}`; pin a version"
        );
    }
}

/// A restart policy is what makes the difference between a VPS that survives a
/// reboot and one that needs somebody to notice.
#[test]
fn every_service_restarts_itself() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let services = get(&docs[0], "services").expect("services");

    for name in service_names(&docs[0]) {
        let svc = get(services, &name).expect("named service");
        let restart = get(svc, "restart").and_then(|r| r.as_str());
        assert_eq!(
            restart,
            Some("unless-stopped"),
            "`{name}` has restart={restart:?}"
        );
    }
}

/// Everything with state keeps it in a named volume. An anonymous volume is
/// discarded by `docker compose down -v` *and* orphaned by a recreate, which
/// is how a database disappears during an upgrade.
#[test]
fn state_lives_in_named_volumes() {
    let text = read("docker-compose.yml");
    let docs = compose_doc(&text);
    let doc = &docs[0];
    let declared: BTreeSet<String> = get(doc, "volumes")
        .and_then(|v| v.as_mapping())
        .map(|m| {
            m.keys()
                .filter_map(|k| k.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    for want in ["postgres-data", "emqx-data", "caddy-data"] {
        assert!(
            declared.contains(want),
            "no named volume `{want}`; declared: {declared:?}"
        );
    }

    let services = get(doc, "services").expect("services");
    for name in service_names(doc) {
        let svc = get(services, &name).expect("named service");
        let mounts: Vec<String> = get(svc, "volumes")
            .and_then(|v| v.as_sequence())
            .map(|seq| {
                seq.iter()
                    .filter_map(|m| m.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        for mount in mounts {
            let source = mount.split(':').next().unwrap_or_default();
            let is_path = source.starts_with('.') || source.starts_with('/');
            assert!(
                is_path || declared.contains(source),
                "`{name}` mounts `{source}`, which is neither a path nor a declared volume"
            );
        }
    }
}
