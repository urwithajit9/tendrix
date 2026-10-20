//! `trowel enrol` — what a hub keeps after Canopy answers (P3-T08b).
//!
//! The network half is one POST and is exercised against the real
//! Canopy by `scripts/canopy-smoke-test.sh`. What is here is the half
//! that outlives the call: which files are written, what is in them,
//! and who can read them. Getting that wrong is quiet — a key readable
//! by every service on the hub still works perfectly.
//!
//! Enrolment is also the one moment a hub learns who to trust, so the
//! refusals matter as much as the writes: a reply missing the root, or
//! carrying something that is not a key, must leave nothing behind.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt as _;

use tendrix_trowel::enrol::{self, Enrolled};

const KEY: &str = "959d9ba912fb3257166dad9ca163804540948de95819653a47924930391c9342";
const LEAF: &str = "-----BEGIN CERTIFICATE-----\nbGVhZg==\n-----END CERTIFICATE-----\n";
const INTER: &str = "-----BEGIN CERTIFICATE-----\naW50ZXI=\n-----END CERTIFICATE-----\n";
const ROOT: &str = "-----BEGIN CERTIFICATE-----\ncm9vdA==\n-----END CERTIFICATE-----\n";

fn answer() -> Enrolled {
    Enrolled {
        device_id: "7c21aa10-0000-4000-8000-000000000002".to_owned(),
        site_id: "7c21aa10-0000-4000-8000-000000000001".to_owned(),
        certificate: LEAF.to_owned(),
        chain: INTER.to_owned(),
        root: ROOT.to_owned(),
        command_signing_key: KEY.to_owned(),
    }
}

struct Hub {
    _dir: tempfile::TempDir,
    etc: std::path::PathBuf,
    var: std::path::PathBuf,
}

fn hub() -> Hub {
    let dir = tempfile::tempdir().expect("tempdir");
    let etc = dir.path().join("etc");
    let var = dir.path().join("var");
    std::fs::create_dir_all(&etc).expect("etc");
    std::fs::create_dir_all(var.join("pollen")).expect("var");
    Hub {
        _dir: dir,
        etc,
        var,
    }
}

fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path)
        .expect("the file should exist")
        .permissions()
        .mode()
        & 0o777
}

// --- what is kept ---------------------------------------------------------

#[test]
fn the_certificate_is_stored_with_its_chain() {
    let h = hub();
    enrol::store(
        &h.etc,
        &h.var,
        "canopy.example.test:8883",
        &answer(),
        LEAF_KEY,
    )
    .expect("store");

    let crt = std::fs::read_to_string(h.var.join("pollen/device.crt")).expect("device.crt");
    assert!(crt.contains("bGVhZg=="), "the leaf");
    assert!(crt.contains("aW50ZXI="), "and the intermediate behind it");
    assert!(
        crt.find("bGVhZg==") < crt.find("aW50ZXI="),
        "leaf first, which is the order a verifier walks"
    );
}

/// The root goes in its own file, not into the chain.
///
/// A trust anchor concatenated onto the certificate a hub *presents*
/// would be sent to the broker on every connection and, worse, would
/// not be where the hub looks for what to believe.
#[test]
fn the_root_is_stored_apart_from_the_chain() {
    let h = hub();
    enrol::store(
        &h.etc,
        &h.var,
        "canopy.example.test:8883",
        &answer(),
        LEAF_KEY,
    )
    .expect("store");

    let root = std::fs::read_to_string(h.var.join("pollen/canopy-root.crt")).expect("root");
    assert!(root.contains("cm9vdA=="));

    let crt = std::fs::read_to_string(h.var.join("pollen/device.crt")).expect("device.crt");
    assert!(
        !crt.contains("cm9vdA=="),
        "the root is not something to present"
    );
}

/// SEC-006. The key is the hub's identity: anything that can read it can
/// be this hub.
#[test]
fn the_private_key_is_readable_only_by_its_owner() {
    let h = hub();
    enrol::store(
        &h.etc,
        &h.var,
        "canopy.example.test:8883",
        &answer(),
        LEAF_KEY,
    )
    .expect("store");

    assert_eq!(mode(&h.var.join("pollen/device.key")), 0o600);
    // The certificate and the root are public by nature; saying so
    // keeps anybody from "fixing" them to 600 and breaking a reader.
    assert_eq!(mode(&h.var.join("pollen/device.crt")), 0o644);
    assert_eq!(mode(&h.var.join("pollen/canopy-root.crt")), 0o644);
}

#[test]
fn the_config_names_what_pollen_needs() {
    let h = hub();
    enrol::store(
        &h.etc,
        &h.var,
        "canopy.example.test:8883",
        &answer(),
        LEAF_KEY,
    )
    .expect("store");

    let c = tendrix_hub_common::config::load_canopy(&h.etc.join("canopy.toml"))
        .expect("the file enrolment just wrote must load");
    assert_eq!(c.endpoint, "canopy.example.test:8883");
    assert_eq!(c.site_id, "7c21aa10-0000-4000-8000-000000000001");
    assert_eq!(c.device_id, "7c21aa10-0000-4000-8000-000000000002");
    assert_eq!(c.command_key, KEY);
}

// --- what is refused ------------------------------------------------------

/// A reply with no root leaves a hub that cannot verify anybody, and
/// the tempting fix — fall back to the public roots — would let any
/// certificate for the broker's name through.
#[test]
fn a_reply_without_a_root_is_refused() {
    let h = hub();
    let mut reply = answer();
    reply.root = String::new();

    assert!(enrol::store(&h.etc, &h.var, "canopy.example.test:8883", &reply, LEAF_KEY).is_err());
    assert!(
        !h.etc.join("canopy.toml").exists(),
        "nothing is written when the reply cannot be used"
    );
}

#[test]
fn a_reply_whose_command_key_is_not_a_key_is_refused() {
    let h = hub();
    let mut reply = answer();
    reply.command_signing_key = "not-a-key".to_owned();

    assert!(enrol::store(&h.etc, &h.var, "canopy.example.test:8883", &reply, LEAF_KEY).is_err());
    assert!(!h.var.join("pollen/device.key").exists());
}

#[test]
fn a_reply_with_no_certificate_is_refused() {
    let h = hub();
    let mut reply = answer();
    reply.certificate = String::new();

    assert!(enrol::store(&h.etc, &h.var, "canopy.example.test:8883", &reply, LEAF_KEY).is_err());
}

/// Enrolling twice would overwrite a working identity with a new one,
/// and the hub's old certificate stays valid at Canopy until it
/// expires. Refusing makes "did this hub already enrol?" a question
/// with an answer.
#[test]
fn enrolling_again_is_refused_rather_than_overwriting() {
    let h = hub();
    enrol::store(
        &h.etc,
        &h.var,
        "canopy.example.test:8883",
        &answer(),
        LEAF_KEY,
    )
    .expect("the first time");

    let err = enrol::store(
        &h.etc,
        &h.var,
        "elsewhere.example.test:8883",
        &answer(),
        LEAF_KEY,
    )
    .expect_err("the second time");
    assert!(
        format!("{err}").contains("already"),
        "the message should say why: {err}"
    );

    let c = tendrix_hub_common::config::load_canopy(&h.etc.join("canopy.toml")).expect("load");
    assert_eq!(
        c.endpoint, "canopy.example.test:8883",
        "the working identity is untouched"
    );
}

/// A key that is not a key would be found at the first connection,
/// which is a worse place to find it than here.
#[test]
fn a_key_that_is_not_pem_is_refused() {
    let h = hub();
    assert!(enrol::store(
        &h.etc,
        &h.var,
        "canopy.example.test:8883",
        &answer(),
        "this is not a private key"
    )
    .is_err());
}

const LEAF_KEY: &str = "-----BEGIN PRIVATE KEY-----\na2V5\n-----END PRIVATE KEY-----\n";

// --- how the call may be made --------------------------------------------

/// Enrolment over plain HTTP hands the claim token and the trust
/// anchor to anyone on the path, and substituting the anchor is not a
/// subtle attack: every connection the hub makes afterwards is checked
/// against whatever it was told here.
#[test]
fn enrolling_over_plain_http_is_refused() {
    for url in [
        "http://canopy.example.test",
        "http://203.0.113.10:8080",
        "http://api.tendrix.example/v1",
    ] {
        assert!(
            enrol::check_api_url(url).is_err(),
            "{url} should be refused"
        );
    }
}

/// Except to this machine, where there is no path to be on. `make
/// canopy-dev` serves Caddy on `localhost:8080`, and a developer should
/// not have to stand up a public certificate to enrol a test hub.
#[test]
fn plain_http_to_this_machine_is_allowed() {
    for url in [
        "http://localhost:8080",
        "http://127.0.0.1:8080",
        "http://[::1]:8080",
    ] {
        assert!(enrol::check_api_url(url).is_ok(), "{url} should be allowed");
    }
}

#[test]
fn https_is_allowed_anywhere() {
    assert!(enrol::check_api_url("https://api.tendrix.example").is_ok());
}

/// A host that merely *starts* with something local is not local.
#[test]
fn a_hostname_that_only_looks_local_is_refused() {
    for url in [
        "http://localhost.evil.example",
        "http://127.0.0.1.evil.example",
        "http://notlocalhost",
    ] {
        assert!(
            enrol::check_api_url(url).is_err(),
            "{url} should be refused"
        );
    }
}
