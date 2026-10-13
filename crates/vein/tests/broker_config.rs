//! The generated Mosquitto configuration (P1-T07, HUB-030…032, PRO-033).
//!
//! `tendrix-vein` renders this file; Mosquitto enforces what it says. A wrong
//! line here is a security hole that no amount of correct Rust elsewhere fixes,
//! so each setting below is asserted individually rather than by comparing the
//! whole file to a golden copy — a golden copy tells you *that* something
//! changed, not *what it means*.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_vein::acl::Service;
use tendrix_vein::broker::{self, BrokerPaths, Credentials, DeviceListener, Listeners};

fn paths() -> BrokerPaths {
    BrokerPaths::default_layout()
}

fn conf() -> String {
    broker::render_conf("home-1", &paths()).expect("render mosquitto.conf")
}

/// Finds the settings that apply to one `listener` block.
fn listener_block(conf: &str, header: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in conf.lines() {
        let line = line.trim();
        if line.starts_with("listener ") {
            inside = line == header;
            continue;
        }
        if inside && !line.is_empty() && !line.starts_with('#') {
            out.push(line.to_owned());
        }
    }
    assert!(!out.is_empty(), "no listener block found for {header:?}");
    out
}

// ---------------------------------------------------------------------------
// PRO-033 — anonymous clients are rejected; :1883 is bound to localhost only
// ---------------------------------------------------------------------------

/// The service listener must be reachable only from the machine itself. Bound to
/// `0.0.0.0` it would accept MQTT from the home network with nothing but a token
/// in the way, and the topic ACLs assume the token is the *second* barrier.
#[test]
fn the_service_listener_is_bound_to_localhost() {
    let c = conf();
    assert!(
        c.contains("listener 1883 127.0.0.1"),
        "the service listener must name 127.0.0.1 explicitly:\n{c}"
    );
    assert!(
        !c.contains("listener 1883\n") && !c.contains("listener 1883 0.0.0.0"),
        "the service listener must not be bound to every interface:\n{c}"
    );
}

#[test]
fn anonymous_access_is_refused_on_every_listener() {
    let c = conf();
    assert!(
        !c.contains("allow_anonymous true"),
        "anonymous access must never be enabled:\n{c}"
    );
    // With per-listener settings, each listener needs its own statement: a
    // global one does not carry over.
    for header in ["listener 1883 127.0.0.1", "listener 8883 0.0.0.0"] {
        let block = listener_block(&c, header);
        assert!(
            block.iter().any(|l| l == "allow_anonymous false"),
            "{header} does not refuse anonymous clients: {block:?}"
        );
    }
}

/// Without this, Mosquitto applies one global security policy and the two
/// listeners cannot have different authentication or different ACL files — which
/// is the whole design (HUB-030).
#[test]
fn per_listener_settings_are_enabled() {
    assert!(
        conf().contains("per_listener_settings true"),
        "the two listeners need separate security settings"
    );
}

// ---------------------------------------------------------------------------
// HUB-030 — services on 127.0.0.1:1883, devices on :8883 over TLS
// ---------------------------------------------------------------------------

#[test]
fn the_service_listener_uses_tokens_and_the_service_acl() {
    let block = listener_block(&conf(), "listener 1883 127.0.0.1");
    let p = paths();
    assert!(
        block
            .iter()
            .any(|l| l == &format!("password_file {}", p.passwd_file.display())),
        "service tokens are not configured: {block:?}"
    );
    assert!(
        block
            .iter()
            .any(|l| l == &format!("acl_file {}", p.services_acl.display())),
        "the service ACL is not applied: {block:?}"
    );
    assert!(
        !block.iter().any(|l| l.starts_with("require_certificate")),
        "the service listener is plaintext on loopback; it must not demand certs"
    );
}

/// SEC-002: device traffic is TLS 1.3 with mutual authentication. The device's
/// identity comes from its certificate, and `use_identity_as_username` is what
/// makes the `%u` in the device ACL mean "this certificate's common name".
/// Without it every device would share one anonymous identity and PRO-031 would
/// be unenforceable.
#[test]
fn the_device_listener_demands_client_certificates() {
    let block = listener_block(&conf(), "listener 8883 0.0.0.0");
    let p = paths();
    for required in [
        "require_certificate true".to_owned(),
        "use_identity_as_username true".to_owned(),
        format!("cafile {}", p.device_ca.display()),
        format!("certfile {}", p.server_cert.display()),
        format!("keyfile {}", p.server_key.display()),
        format!("acl_file {}", p.devices_acl.display()),
    ] {
        assert!(
            block.iter().any(|l| l == &required),
            "the device listener is missing {required:?}: {block:?}"
        );
    }
    assert!(
        block
            .iter()
            .any(|l| l.contains("tls_version") && (l.contains("tlsv1.3") || l.contains("tlsv1.2"))),
        "no minimum TLS version set: {block:?}"
    );
    // A device must not be able to authenticate with a password instead of a
    // certificate; that would sidestep the device CA entirely (CLD-002).
    assert!(
        !block.iter().any(|l| l.starts_with("password_file")),
        "the device listener must authenticate by certificate only: {block:?}"
    );
}

#[test]
fn the_two_listeners_use_different_acl_files() {
    let p = paths();
    assert_ne!(
        p.services_acl, p.devices_acl,
        "sharing one ACL file would let a service inherit the device patterns"
    );
}

// ---------------------------------------------------------------------------
// HUB-032 — 200 devices, 50 msg/s, reconnect storms without QoS 1 loss
// ---------------------------------------------------------------------------

/// Mosquitto's defaults are tuned for a small broker; a reconnect storm of 200
/// clients with queued QoS 1 messages will silently drop them unless the queue
/// and inflight limits are raised.
#[test]
fn the_capacity_limits_are_raised_for_the_expected_fleet() {
    let c = conf();
    let value = |key: &str| -> u64 {
        c.lines()
            .find_map(|l| l.trim().strip_prefix(&format!("{key} ")))
            .unwrap_or_else(|| panic!("{key} is not set:\n{c}"))
            .trim()
            .parse()
            .unwrap_or_else(|_| panic!("{key} is not a number"))
    };
    assert!(
        value("max_connections") >= 250,
        "HUB-032 expects 200 devices plus the hub services"
    );
    assert!(
        value("max_queued_messages") >= 1000,
        "a reconnect storm must not drop queued QoS 1 messages"
    );
    assert!(value("max_inflight_messages") >= 100);
}

/// Persistence is what carries a queued QoS 1 message across a broker restart.
#[test]
fn persistence_is_on_and_lives_under_var_lib() {
    let c = conf();
    assert!(c.contains("persistence true"), "persistence is off:\n{c}");
    let p = paths();
    assert!(
        c.contains(&format!(
            "persistence_location {}",
            p.persistence_dir.display()
        )),
        "persistence location is not under /var/lib/tendrix:\n{c}"
    );
}

// ---------------------------------------------------------------------------
// HUB-031 — per-client authentication (service tokens)
// ---------------------------------------------------------------------------

#[test]
fn credentials_are_generated_for_every_service() {
    let creds = Credentials::generate().expect("generate credentials");
    for s in Service::all() {
        let token = creds
            .token(s)
            .unwrap_or_else(|| panic!("no token for {}", s.username()));
        assert!(
            token.len() >= 32,
            "{} has a short token ({} chars)",
            s.username(),
            token.len()
        );
    }
    // No two services share a token, or the ACL cannot tell them apart.
    let mut tokens: Vec<&str> = Service::all()
        .iter()
        .filter_map(|s| creds.token(*s))
        .collect();
    let n = tokens.len();
    tokens.sort_unstable();
    tokens.dedup();
    assert_eq!(n, tokens.len(), "two services share a token");
}

/// The password file holds Mosquitto's PBKDF2 hashes, never the tokens.
#[test]
fn the_password_file_contains_hashes_not_tokens() {
    let creds = Credentials::generate().expect("generate");
    let file = creds.password_file();
    for s in Service::all() {
        let token = creds.token(s).expect("token");
        assert!(
            !file.contains(token),
            "{}'s token appears in the password file in clear",
            s.username()
        );
        assert!(
            file.contains(&format!("{}:$7$", s.username())),
            "{} has no PBKDF2 entry:\n{file}",
            s.username()
        );
    }
}

/// A hash must verify against its own token and reject anything else, or the
/// service listener would accept the wrong credential.
#[test]
fn a_generated_hash_verifies_only_the_right_token() {
    let creds = Credentials::generate().expect("generate");
    let token = creds.token(Service::Heartwood).expect("token");
    let entry = creds
        .password_file()
        .lines()
        .find(|l| l.starts_with("heartwood:"))
        .expect("heartwood entry")
        .to_owned();
    let hash = entry.split_once(':').expect("split").1;

    assert!(
        broker::verify_password(hash, token),
        "the hash does not verify its own token"
    );
    assert!(
        !broker::verify_password(hash, "wrong"),
        "the hash accepted the wrong token"
    );
    assert!(
        !broker::verify_password(hash, ""),
        "the hash accepted an empty token"
    );
    let other = creds.token(Service::Cambium).expect("token");
    assert!(
        !broker::verify_password(hash, other),
        "heartwood's hash accepted cambium's token"
    );
}

/// Two runs must not produce the same secrets, and a repeated token must not
/// produce the same hash: the salt has to be per-entry.
#[test]
fn secrets_are_fresh_each_time() {
    let a = Credentials::generate().expect("generate");
    let b = Credentials::generate().expect("generate");
    assert_ne!(
        a.token(Service::Heartwood),
        b.token(Service::Heartwood),
        "tokens are not random"
    );
    let salt_of = |c: &Credentials| {
        c.password_file()
            .lines()
            .find(|l| l.starts_with("heartwood:"))
            .expect("entry")
            // "$7$101$salt$hash" splits to ["", "7", "101", salt, hash].
            .split('$')
            .nth(3)
            .expect("salt")
            .to_owned()
    };
    assert_ne!(salt_of(&a), salt_of(&b), "the salt is not per-entry");
}

// ---------------------------------------------------------------------------
// The site id reaches the ACL files, not the broker config
// ---------------------------------------------------------------------------

#[test]
fn a_site_id_that_would_break_topics_is_refused() {
    for bad in ["", "home/1", "home+1", "home#1"] {
        assert!(
            broker::render_conf(bad, &paths()).is_err(),
            "site id {bad:?} must be refused"
        );
    }
}

/// The defaults must be the ports the spec names. Tests override them to run
/// side by side, so nothing else would notice if a default drifted.
#[test]
fn the_default_listeners_are_the_ones_the_spec_specifies() {
    let l = tendrix_vein::Listeners::spec_default();
    assert_eq!(l.service_port, 1883, "spec 05 §5.3 / HUB-030");
    assert_eq!(l.device_port, 8883, "spec 05 §5.3 / HUB-030");
    assert_eq!(
        l.device_bind, "0.0.0.0",
        "devices connect over Wi-Fi, so this one is not loopback"
    );
}

/// Debian and Ubuntu confine `/usr/sbin/mosquitto` with AppArmor. The shipped
/// profile permits `/etc/mosquitto/*` (direct children only), `conf.d/**`,
/// `certs/**`, `ca_certificates/**`, and one writable file under
/// `/var/lib/mosquitto`. Paths outside that set produce "Unable to open config
/// file" with no other clue, so the deployed layout has to stay inside it
/// (DEVELOPMENT.md finding 22).
#[test]
fn the_deployed_paths_are_ones_apparmor_permits() {
    let p = BrokerPaths::default_layout();

    for (name, path) in [
        ("conf_file", &p.conf_file),
        ("services_acl", &p.services_acl),
        ("devices_acl", &p.devices_acl),
        ("passwd_file", &p.passwd_file),
    ] {
        let s = path.to_string_lossy();
        assert!(
            s.starts_with("/etc/mosquitto/"),
            "{name} is outside /etc/mosquitto: {s}"
        );
        // `*` does not cross a separator, so these must be direct children.
        let rest = s.trim_start_matches("/etc/mosquitto/");
        assert!(
            !rest.contains('/'),
            "{name} is in a subdirectory, which `/etc/mosquitto/*` does not cover: {s}"
        );
    }

    // Certificates have their own `**` rules, so subdirectories are fine there.
    assert!(p
        .device_ca
        .to_string_lossy()
        .starts_with("/etc/mosquitto/ca_certificates/"));
    for cert in [&p.server_cert, &p.server_key] {
        assert!(cert.to_string_lossy().starts_with("/etc/mosquitto/certs/"));
    }
    assert!(p
        .persistence_dir
        .to_string_lossy()
        .starts_with("/var/lib/mosquitto"));
}

/// The layout test above checks `default_layout()`. The binary has to *use*
/// it — and until P1-T15 it did not: `main` built its paths from
/// `TENDRIX_ETC`, which defaults to `/etc/tendrix`, so a deployed hub wrote
/// `/etc/tendrix/mosquitto/tendrix.conf` and AppArmor refused to let the
/// broker read it (finding 22). The layout was pinned in one place and
/// computed in another, and nothing compared them.
///
/// So this is the test that matters: the paths the binary resolves with no
/// environment set are exactly the ones AppArmor permits.
#[test]
fn the_paths_the_binary_resolves_are_the_deployed_ones() {
    let resolved = BrokerPaths::from_env(|_| None);
    assert_eq!(
        resolved,
        BrokerPaths::default_layout(),
        "the binary's default broker paths are not the deployed layout"
    );
}

/// A test or a development run needs to put them somewhere writable, so the
/// override exists — but it is a separate variable from `TENDRIX_ETC`,
/// because the broker's files and the hub's configuration genuinely live in
/// different places and conflating them is what caused the bug above.
#[test]
fn the_broker_paths_can_be_moved_for_a_development_run() {
    let resolved = BrokerPaths::from_env(|key| match key {
        "TENDRIX_BROKER_ETC" => Some("/tmp/t/etc".to_owned()),
        "TENDRIX_BROKER_VAR" => Some("/tmp/t/var".to_owned()),
        _ => None,
    });
    assert_eq!(
        resolved.conf_file,
        std::path::Path::new("/tmp/t/etc/mosquitto/tendrix.conf")
    );
    assert_eq!(
        resolved.persistence_dir,
        std::path::Path::new("/tmp/t/var/mosquitto")
    );
}

/// `TENDRIX_ETC` moves the hub's own configuration and must not drag the
/// broker's files with it — that coupling was the bug.
#[test]
fn moving_the_hub_config_does_not_move_the_brokers_files() {
    let resolved = BrokerPaths::from_env(|key| match key {
        "TENDRIX_ETC" => Some("/tmp/somewhere/else".to_owned()),
        _ => None,
    });
    assert_eq!(resolved, BrokerPaths::default_layout());
}

/// A hub on its first boot has no device certificates: the CA is created when
/// devices are provisioned (P3-T04), not when the package is installed. Until
/// P1-T15 the rendered config named those files unconditionally, and
/// Mosquitto refuses to start when `cafile` does not exist — so a freshly
/// installed hub could not bring up its broker at all, and therefore could
/// not run the local API either.
///
/// The fixture never saw it because it generates certificates before starting
/// the broker, which is the same shape as finding 22: the test provided
/// something the deployment did not.
#[test]
fn the_device_listener_is_omitted_until_its_certificates_exist() {
    let dir = tempfile::tempdir().expect("tempdir");
    let p = BrokerPaths::under(dir.path(), dir.path());
    // Nothing on disk yet, so this is what the binary would decide.
    assert_eq!(DeviceListener::for_paths(&p), DeviceListener::Disabled);
    let conf = broker::render_conf_with(
        "home-1",
        &p,
        &Listeners::spec_default(),
        DeviceListener::for_paths(&p),
    )
    .expect("render");
    // Directives, not raw text: the comment explaining the omission mentions
    // `cafile` by name, and matching on that would pass for the wrong reason.
    let directives = |c: &str| -> Vec<String> {
        c.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(ToOwned::to_owned)
            .collect()
    };
    let set = directives(&conf);
    assert!(
        !set.iter().any(|l| l.starts_with("cafile")),
        "the config names a CA that does not exist, so mosquitto will not start:\n{conf}"
    );
    assert_eq!(
        set.iter().filter(|l| l.starts_with("listener ")).count(),
        1,
        "expected only the service listener:\n{conf}"
    );
    assert!(
        conf.contains("not yet listening") && conf.contains("ca_certificates"),
        "nothing in the file explains why devices cannot connect yet, so the \
         next person to read it has only an absence to go on:\n{conf}"
    );

    // Once provisioning has written them, the listener appears.
    for f in [&p.device_ca, &p.server_cert, &p.server_key] {
        if let Some(parent) = f.parent() {
            std::fs::create_dir_all(parent).expect("dir");
        }
        std::fs::write(f, "x").expect("write");
    }
    assert_eq!(DeviceListener::for_paths(&p), DeviceListener::Enabled);
    let conf = broker::render_conf_with(
        "home-1",
        &p,
        &Listeners::spec_default(),
        DeviceListener::for_paths(&p),
    )
    .expect("render");
    let set = directives(&conf);
    assert!(
        set.iter().any(|l| l.starts_with("cafile"))
            && set.iter().any(|l| l == "require_certificate true"),
        "the device listener did not come back once its certificates existed:\n{conf}"
    );
    assert_eq!(
        set.iter().filter(|l| l.starts_with("listener ")).count(),
        2,
        "both listeners should be configured once provisioning has run:\n{conf}"
    );
}
