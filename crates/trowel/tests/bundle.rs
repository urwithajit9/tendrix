//! `trowel bundle` (P1-T13 Done-when, HUB-073).
//!
//! A diagnostic bundle is made to be **sent to someone** — attached to an
//! email, dropped in a forum thread, handed to whoever is helping. That is the
//! whole threat model, and it is why this file is longer than the feature.
//!
//! The test plants real-shaped secrets in a fake hub and then asserts that
//! none of them survive into the archive. Planted rather than invented on the
//! spot: a redactor is only as good as the formats it has seen, so each
//! planted value is a format that actually occurs in this system — a Mosquitto
//! `$7$` hash, a bearer token in a log line, a password in a cloud URL, a
//! DER private key, the API token table.
//!
//! The second half matters as much as the first. A bundle that redacted
//! everything would pass a secrets test and be useless to the person trying to
//! help, so the tests below also assert that what is left is still
//! diagnosable, and still parses.

#![allow(clippy::expect_used, clippy::panic)]

use std::path::Path;

use tendrix_trowel::bundle::{self, BundlePaths};

/// Every one of these is planted somewhere a real hub would hold one. None may
/// appear anywhere in the archive.
const PLANTED: &[&str] = &[
    "SECRET-CLOUD-TOKEN",
    "SECRET-MQTT-PASSWORD",
    "SECRET-BEARER-TOKEN",
    "SECRET-BASIC-PASSWORD",
    "SECRET-API-TOKEN-HASH-0123456789abcdef",
    "SECRET-PRIVATE-KEY-MATERIAL",
];

/// A hub with something secret in every place one can be.
fn plant(dir: &Path) -> BundlePaths {
    let etc = dir.join("etc/tendrix");
    let var = dir.join("var/lib/tendrix");
    let mosquitto = dir.join("etc/mosquitto");
    std::fs::create_dir_all(&etc).expect("etc");
    std::fs::create_dir_all(&var).expect("var");
    std::fs::create_dir_all(&mosquitto).expect("mosquitto");

    // A cloud endpoint with credentials in the URL. People do this.
    std::fs::write(
        etc.join("site.toml"),
        r#"# The balcony hub.
site_id = "home-1"
name = "Balcony"
lat = 37.56
lon = 126.98
utc_offset_s = 32400
cloud_endpoint = "https://hub:SECRET-CLOUD-PASSWORD@canopy.example/ingest?token=SECRET-CLOUD-TOKEN"
"#,
    )
    .expect("site.toml");

    std::fs::write(
        etc.join("heartwood.toml"),
        r#"supply = "mains_master"
max_run_s = 1200

[[valve]]
id = 1
stem = "stem-a"
output = 1
expected_lpm = 1.6

[master]
stem = "stem-a"
output = 5
"#,
    )
    .expect("heartwood.toml");

    // Mosquitto's password file: a `$7$` PBKDF2 record per user.
    std::fs::write(
        mosquitto.join("tendrix.passwd"),
        "cambium:$7$101$SECRET-MQTT-PASSWORD$SECRET-MQTT-PASSWORD-HASH\n",
    )
    .expect("passwd");

    // hub-api's token table. Hashes, not tokens — but still not something to
    // post in a forum thread. Under the per-service layout the hub really
    // uses (`hub_common::paths`), so this plants secrets where they would
    // actually be rather than where they used to be.
    std::fs::create_dir_all(var.join("api")).expect("api dir");
    std::fs::write(
        var.join("api/api-tokens"),
        "# Tendrix API token hashes. Not the tokens.\nSECRET-API-TOKEN-HASH-0123456789abcdef\n",
    )
    .expect("api-tokens");

    // The TLS private key.
    std::fs::write(
        var.join("api/hub-api.key.der"),
        b"SECRET-PRIVATE-KEY-MATERIAL".as_slice(),
    )
    .expect("key");
    std::fs::write(
        var.join("api/hub-api.cert.der"),
        b"a certificate".as_slice(),
    )
    .expect("cert");

    // Databases, which are large and full of personal data (where the garden
    // is, when the house is empty).
    for (dir, name) in [("cambium", "cambium.db"), ("rings", "rings.db")] {
        std::fs::create_dir_all(var.join(dir)).expect("state dir");
        std::fs::write(var.join(dir).join(name), b"sqlite".as_slice()).expect("db");
    }

    BundlePaths {
        etc: etc.clone(),
        var,
        mosquitto_conf: mosquitto,
    }
}

/// Log text of the kind `journalctl` would hand over, with secrets in the
/// shapes they really appear in.
fn planted_logs() -> String {
    [
        "Oct 14 09:00:01 hub tendrix-hub-api[812]: rejected an unknown API token",
        "Oct 14 09:00:02 hub tendrix-hub-api[812]: GET /local/v1/sites/home-1 authorization=\"Bearer SECRET-BEARER-TOKEN\"",
        "Oct 14 09:00:03 hub tendrix-cambium[804]: connecting with password=SECRET-BASIC-PASSWORD",
        "Oct 14 09:00:04 hub tendrix-vein[801]: client cambium connected",
        "Oct 14 09:00:05 hub tendrix-heartwood[802]: valve command stem=stem-a output=1 open=true",
        "Oct 14 09:00:06 hub tendrix-hub-api[812]: TENDRIX_MQTT_TOKEN=SECRET-MQTT-PASSWORD",
    ]
    .join("\n")
}

fn build(dir: &Path) -> (std::path::PathBuf, bundle::Report) {
    let paths = plant(dir);
    let out = dir.join("bundle.tar.gz");
    let report = bundle::build(&paths, &out, &planted_logs(), "status text here").expect("bundle");
    (out, report)
}

/// Every member of the archive, as (name, contents).
fn members(archive: &Path) -> Vec<(String, String)> {
    let file = std::fs::File::open(archive).expect("open");
    let gz = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(gz);
    let mut out = Vec::new();
    for entry in tar.entries().expect("entries") {
        let mut entry = entry.expect("entry");
        let name = entry.path().expect("path").display().to_string();
        let mut body = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut body).expect("read");
        out.push((name, String::from_utf8_lossy(&body).into_owned()));
    }
    out
}

// ---------------------------------------------------------------------------
// The Done-when
// ---------------------------------------------------------------------------

#[test]
fn no_planted_secret_survives_into_the_bundle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (archive, _report) = build(dir.path());

    // Belt: the compressed bytes. Catches a secret in a member name, in a
    // header, or in a file nobody thought to read back.
    let raw = std::fs::read(&archive).expect("read");
    let decompressed = {
        use std::io::Read as _;
        let mut gz = flate2::read::GzDecoder::new(raw.as_slice());
        let mut s = Vec::new();
        gz.read_to_end(&mut s).expect("decompress");
        s
    };
    let whole = String::from_utf8_lossy(&decompressed);
    for secret in PLANTED {
        assert!(
            !whole.contains(secret),
            "{secret} is in the bundle; it would be sent to whoever is helping"
        );
    }

    // Braces: per member, with a message that names where it leaked.
    for (name, body) in members(&archive) {
        for secret in PLANTED {
            assert!(!body.contains(secret), "{secret} leaked through {name}");
        }
    }
}

/// The key material and the token table are not redacted — they are **not
/// included at all**. Redacting a DER key would mean deciding which bytes of
/// it are secret, and all of them are.
#[test]
fn files_that_are_entirely_secret_are_never_members() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (archive, report) = build(dir.path());
    let names: Vec<String> = members(&archive).into_iter().map(|(n, _)| n).collect();

    for excluded in ["hub-api.key.der", "api-tokens", "tendrix.passwd"] {
        assert!(
            !names.iter().any(|n| n.contains(excluded)),
            "{excluded} is in the bundle: {names:?}"
        );
    }
    // And the report says so, so the person running it can see what was held
    // back rather than wondering why support cannot reproduce the problem.
    assert!(
        report.excluded.iter().any(|e| e.contains("api-tokens")),
        "the report does not mention the files it withheld: {:?}",
        report.excluded
    );
}

/// The other half of the Done-when, and the one a secrets test cannot imply:
/// a bundle that redacted everything would also pass. What is left has to be
/// enough to diagnose with.
#[test]
fn the_bundle_is_still_worth_sending() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (archive, _report) = build(dir.path());
    let members = members(&archive);
    let find = |needle: &str| {
        members
            .iter()
            .find(|(n, _)| n.contains(needle))
            .map(|(_, b)| b.clone())
    };

    let heartwood = find("heartwood.toml").expect("heartwood.toml is missing");
    assert!(
        heartwood.contains("expected_lpm") && heartwood.contains("mains_master"),
        "the safety configuration was redacted away: {heartwood}"
    );

    let site = find("site.toml").expect("site.toml is missing");
    assert!(
        site.contains("home-1") && site.contains("Balcony"),
        "the site identity was redacted away: {site}"
    );

    let logs = find("logs").expect("logs are missing");
    assert!(
        logs.contains("valve command stem=stem-a"),
        "the logs were redacted away: {logs}"
    );
    assert!(
        logs.lines().count() >= 6,
        "lines were dropped rather than redacted: {logs}"
    );

    assert!(find("status").is_some(), "the status summary is missing");
}

/// Redaction must leave the file readable. A regex that swallowed the line, or
/// the closing quote, would produce a bundle nobody can parse — and the person
/// helping would not know whether that was the bug.
#[test]
fn a_redacted_config_still_parses() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (archive, _report) = build(dir.path());
    for (name, body) in members(&archive) {
        if name.ends_with(".toml") {
            toml::from_str::<toml::Value>(&body)
                .unwrap_or_else(|e| panic!("{name} no longer parses after redaction: {e}\n{body}"));
        }
    }
}

// ---------------------------------------------------------------------------
// The redactor itself
// ---------------------------------------------------------------------------

/// Each case is a shape that occurs in this system. Listing them here, rather
/// than only through a built bundle, is what makes a new secret format cheap
/// to add a case for.
#[test]
fn every_secret_shape_is_redacted() {
    let cases = [
        (
            "authorization=\"Bearer abcdef0123456789\"",
            "abcdef0123456789",
        ),
        ("Authorization: Bearer abcdef0123456789", "abcdef0123456789"),
        ("password=hunter2hunter2", "hunter2hunter2"),
        ("password = \"hunter2hunter2\"", "hunter2hunter2"),
        ("passwd: hunter2hunter2", "hunter2hunter2"),
        ("TENDRIX_MQTT_TOKEN=abcdef0123456789", "abcdef0123456789"),
        ("api_key = \"abcdef0123456789\"", "abcdef0123456789"),
        ("token=abcdef0123456789", "abcdef0123456789"),
        ("secret: abcdef0123456789", "abcdef0123456789"),
        (
            "https://hub:hunter2hunter2@canopy.example/ingest",
            "hunter2hunter2",
        ),
        (
            "cambium:$7$101$c2FsdA==$aGFzaA==",
            "$7$101$c2FsdA==$aGFzaA==",
        ),
        (
            "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBg\n-----END PRIVATE KEY-----",
            "MIIEvQIBADANBg",
        ),
    ];
    for (line, secret) in cases {
        let out = bundle::redact(line);
        assert!(
            !out.contains(secret),
            "{secret:?} survived redaction of {line:?} as {out:?}"
        );
        assert!(
            out.contains(bundle::REDACTED),
            "{line:?} was dropped rather than redacted: {out:?}"
        );
    }
}

/// The opposite failure, and the easy one to ship: a redactor so eager that
/// the bundle says nothing. Each of these looks a little like a secret and is
/// not one.
#[test]
fn ordinary_lines_are_left_alone() {
    for line in [
        "site_id = \"home-1\"",
        "valve command stem=stem-a output=1 open=true seq=42",
        "rejected an unknown API token",
        "expected_lpm = 1.6",
        "lockout: Leak { sensor: SensorId(1) }",
        "GET /local/v1/sites/home-1/zones 200",
        "max_run_s = 1200",
        "level=info service=heartwood",
    ] {
        assert_eq!(
            bundle::redact(line),
            line,
            "an ordinary line was redacted: {line:?}"
        );
    }
}

/// A secret the redactor has never seen must not reach the archive because
/// nobody wrote a pattern for it. Files are chosen by allowlist, so a new file
/// appearing in `/var/lib/tendrix` is excluded until someone decides it is
/// safe — the failure direction being "support asks for one more file" rather
/// than "a key was published".
#[test]
fn a_file_nobody_has_considered_is_excluded() {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = plant(dir.path());
    std::fs::write(
        paths.var.join("pollen-refresh-token"),
        "SOMETHING-NOBODY-WROTE-A-PATTERN-FOR",
    )
    .expect("write");

    let out = dir.path().join("bundle.tar.gz");
    bundle::build(&paths, &out, "", "").expect("bundle");

    for (name, body) in members(&out) {
        assert!(
            !body.contains("SOMETHING-NOBODY-WROTE-A-PATTERN-FOR"),
            "an unconsidered file was included through {name}"
        );
    }
}

/// `redact` withholds everything if a pattern fails to compile, which is the
/// safe behaviour and a useless bundle. This is the test that makes sure the
/// shipped build never takes that path.
#[test]
fn every_redaction_pattern_compiles() {
    assert!(
        bundle::redactor_is_usable(),
        "a redaction pattern in bundle.rs is malformed, so every bundle would \
         be withheld in full"
    );
}
