//! The systemd units (P1-T15, spec 02 §2.5, SEC-006).
//!
//! A unit file is configuration that only ever runs on a real hub, which is
//! the worst place to find out it is wrong: a missing `WatchdogSec` means a
//! hung Heartwood is never restarted, a missing `User=` means every service
//! runs as root, and neither shows up in any other test.
//!
//! So these are checked here, against the two documents that specify them:
//! spec 02 §2.5 for the process model (which binary, how it restarts, what
//! watchdog) and SEC-006 for least privilege (its own user, systemd
//! sandboxing). Nothing here starts systemd — it reads the files and
//! compares them to the table.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Spec 02 §2.5, as a table. Graft is in the spec's table too but is a later
/// phase, and a unit for a binary that does not exist would be a unit nobody
/// has run.
///
/// The Unix user and the broker principal are *different names for the same
/// service* — `tendrix-heartwood` owns the files, `heartwood` is what the ACL
/// and the password file call it. Conflating them produced units pointing at
/// token files Vein never writes, so both are in the table.
///
/// `(unit, binary, unix user, broker principal, restart seconds, watchdog seconds)`
const UNITS: &[(&str, &str, &str, &str, u32, u32)] = &[
    ("tendrix-vein", "tendrix-vein", "tendrix-vein", "", 1, 10),
    (
        "tendrix-heartwood",
        "tendrix-heartwood",
        "tendrix-heartwood",
        "heartwood",
        1,
        5,
    ),
    (
        "tendrix-cambium",
        "tendrix-cambium",
        "tendrix-cambium",
        "cambium",
        1,
        10,
    ),
    (
        "tendrix-rings",
        "tendrix-rings",
        "tendrix-rings",
        "rings",
        1,
        30,
    ),
    (
        "tendrix-pollen",
        "tendrix-pollen",
        "tendrix-pollen",
        "pollen",
        1,
        30,
    ),
    (
        "tendrix-api",
        "tendrix-api",
        "tendrix-api",
        "hub-api",
        1,
        30,
    ),
];

/// SEC-006. Each of these closes a door that, left open, turns a bug in one
/// service into a compromised hub.
///
/// They are asserted individually rather than as a blob so a failure names
/// the one that is missing.
const SANDBOX: &[(&str, &str)] = &[
    ("NoNewPrivileges", "yes"),
    // The filesystem is read-only apart from what is granted back below.
    ("ProtectSystem", "strict"),
    ("ProtectHome", "yes"),
    ("PrivateTmp", "yes"),
    ("PrivateDevices", "yes"),
    ("ProtectKernelTunables", "yes"),
    ("ProtectKernelModules", "yes"),
    ("ProtectControlGroups", "yes"),
    ("RestrictSUIDSGID", "yes"),
    ("RestrictRealtime", "yes"),
    ("LockPersonality", "yes"),
    // No writable-and-executable memory: the usual first step after a memory
    // bug, and nothing here needs a JIT.
    ("MemoryDenyWriteExecute", "yes"),
    // Local network only. A hub service has no business opening a raw socket.
    ("RestrictAddressFamilies", "AF_UNIX AF_INET AF_INET6"),
    ("SystemCallArchitectures", "native"),
    ("SystemCallFilter", "@system-service"),
];

fn dir() -> PathBuf {
    // `CARGO_MANIFEST_DIR` is crates/hub-common.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging/systemd")
        .canonicalize()
        .expect("packaging/systemd should exist")
}

/// A unit file as `KEY=value` pairs. Keys can repeat (`ReadWritePaths`), so
/// values are collected rather than overwritten.
fn parse(unit: &str) -> BTreeMap<String, Vec<String>> {
    let path = dir().join(format!("{unit}.service"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            panic!(
                "{}: {line:?} is neither a section nor a setting",
                path.display()
            );
        };
        out.entry(k.trim().to_owned())
            .or_default()
            .push(v.trim().to_owned());
    }
    out
}

fn one<'a>(settings: &'a BTreeMap<String, Vec<String>>, key: &str, unit: &str) -> &'a str {
    let values = settings
        .get(key)
        .unwrap_or_else(|| panic!("{unit}.service has no {key}"));
    assert_eq!(
        values.len(),
        1,
        "{unit}.service sets {key} {} times",
        values.len()
    );
    values.first().expect("checked")
}

// ---------------------------------------------------------------------------
// Spec 02 §2.5 — the process model
// ---------------------------------------------------------------------------

#[test]
fn every_unit_runs_the_binary_the_spec_names() {
    for (unit, binary, _, _, _, _) in UNITS {
        let s = parse(unit);
        let exec = one(&s, "ExecStart", unit);
        assert_eq!(
            exec,
            format!("/usr/bin/{binary}"),
            "{unit}.service runs {exec}, but spec 02 §2.5 says {binary}"
        );
    }
}

/// `Type=notify` is not decoration: the watchdog and the readiness handshake
/// in `hub-common::watchdog` both depend on it, and with `Type=simple`
/// systemd would consider a service ready before it had connected to the
/// broker and would never notice it hang.
#[test]
fn every_unit_is_notify_type_with_the_watchdog_the_spec_gives() {
    for (unit, _, _, _, restart_s, watchdog_s) in UNITS {
        let s = parse(unit);
        assert_eq!(one(&s, "Type", unit), "notify", "{unit}");
        assert_eq!(one(&s, "Restart", unit), "always", "{unit}");
        assert_eq!(one(&s, "RestartSec", unit), restart_s.to_string(), "{unit}");
        assert_eq!(
            one(&s, "WatchdogSec", unit),
            watchdog_s.to_string(),
            "{unit}.service's watchdog disagrees with spec 02 §2.5"
        );
    }
}

/// Heartwood is the one that must come back fastest and be watched hardest:
/// while it is down nothing can open a valve, but nothing can *close* one on
/// a timer either, and the Stem leases are what hold the line (FW-050).
#[test]
fn heartwood_has_the_tightest_watchdog() {
    let heartwood: u32 = UNITS
        .iter()
        .find(|(u, ..)| *u == "tendrix-heartwood")
        .map(|(.., w)| *w)
        .expect("heartwood is in the table");
    for (unit, _, _, _, _, watchdog) in UNITS {
        if *unit != "tendrix-heartwood" {
            assert!(
                *watchdog >= heartwood,
                "{unit} is watched more tightly than Heartwood"
            );
        }
    }
}

/// Everything else needs the broker, and Heartwood needs to be up before
/// anything asks for water.
#[test]
fn the_services_are_ordered_after_the_broker() {
    for (unit, ..) in UNITS {
        if *unit == "tendrix-vein" {
            continue;
        }
        let s = parse(unit);
        let after = s.get("After").map(|v| v.join(" ")).unwrap_or_default();
        assert!(
            after.contains("tendrix-vein.service"),
            "{unit}.service does not wait for the broker: After={after:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// SEC-006 — least privilege
// ---------------------------------------------------------------------------

#[test]
fn no_service_runs_as_root_and_none_shares_a_user() {
    let mut seen = BTreeSet::new();
    for (unit, _, user, _principal, _, _) in UNITS {
        let s = parse(unit);
        let configured = one(&s, "User", unit);
        assert_eq!(configured, *user, "{unit}");
        assert_ne!(configured, "root", "{unit} runs as root");
        assert!(
            seen.insert(configured.to_owned()),
            "{unit} shares the user {configured} with another service, \
             so a bug in one reaches the other's files (SEC-006)"
        );
    }
}

#[test]
fn every_unit_carries_the_full_sandbox() {
    for (unit, ..) in UNITS {
        let s = parse(unit);
        for (key, expected) in SANDBOX {
            let got = s
                .get(*key)
                .map(|v| v.join(" "))
                .unwrap_or_else(|| panic!("{unit}.service is missing {key} (SEC-006)"));
            assert_eq!(got, *expected, "{unit}.service: {key}");
        }
    }
}

/// `ProtectSystem=strict` makes everything read-only, so each service has to
/// be handed back exactly what it writes — and nothing else. The point of the
/// test is the *and nothing else*: a service that was granted the whole of
/// `/var/lib/tendrix` could overwrite Heartwood's saved safety state
/// (HUB-012), and a corrupt state file starts the hub locked out.
#[test]
fn each_service_may_write_only_its_own_state() {
    let expected: BTreeMap<&str, &[&str]> = [
        // The broker owns its own configuration and persistence — and its own
        // state, where it keeps the service credentials and the token files
        // every other unit's LoadCredential reads.
        (
            "tendrix-vein",
            &[
                "/etc/mosquitto",
                "/var/lib/mosquitto",
                "/var/lib/tendrix/vein",
            ][..],
        ),
        ("tendrix-heartwood", &["/var/lib/tendrix/heartwood"][..]),
        ("tendrix-cambium", &["/var/lib/tendrix/cambium"][..]),
        ("tendrix-rings", &["/var/lib/tendrix/rings"][..]),
        // Pollen holds the enrolled certificate, and is the second
        // writer to rings.db: it advances the upload cursor once a
        // batch has reached Canopy.
        (
            "tendrix-pollen",
            &["/var/lib/tendrix/pollen", "/var/lib/tendrix/rings"][..],
        ),
        // hub-api writes its own state, and is granted the two databases it
        // *reads* because SQLite's WAL creates sidecar files beside the file
        // even for a reader. Heartwood's directory is deliberately absent:
        // a corrupt safety state starts the hub locked out (HUB-012).
        (
            "tendrix-api",
            &[
                "/var/lib/tendrix/api",
                "/var/lib/tendrix/cambium",
                "/var/lib/tendrix/rings",
            ][..],
        ),
    ]
    .into_iter()
    .collect();

    for (unit, ..) in UNITS {
        let s = parse(unit);
        let writable: BTreeSet<&str> = s
            .get("ReadWritePaths")
            .map(|v| v.iter().flat_map(|s| s.split_whitespace()).collect())
            .unwrap_or_default();
        let wanted: BTreeSet<&str> = expected
            .get(unit)
            .unwrap_or_else(|| panic!("no expectation recorded for {unit}"))
            .iter()
            .copied()
            .collect();
        assert_eq!(
            writable, wanted,
            "{unit}.service may write {writable:?}, expected {wanted:?}"
        );
    }
}

/// Only hub-api listens for anything outside the hub (HUB-060). Everything
/// else talks to the broker over loopback, so binding a public port would be
/// a mistake worth catching here.
#[test]
fn only_the_api_and_the_broker_are_reachable_from_the_network() {
    for (unit, ..) in UNITS {
        let s = parse(unit);
        let local_only = s
            .get("IPAddressAllow")
            .map(|v| v.join(" "))
            .unwrap_or_default();
        // Pollen is the only hub service that reaches the internet,
        // because that is its whole job (HUB-050). Listed here rather
        // than excepted silently: if a second unit ever needs it, the
        // question "why does that one need the internet?" should be
        // asked out loud.
        if *unit == "tendrix-api" || *unit == "tendrix-vein" || *unit == "tendrix-pollen" {
            assert!(
                !local_only.contains("localhost") || local_only.contains("any"),
                "{unit} must be reachable from the network"
            );
        } else {
            assert_eq!(
                local_only, "localhost",
                "{unit}.service can reach the network; it only needs the broker"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The set of units
// ---------------------------------------------------------------------------

/// A binary that ships with no unit is a service nobody starts, and a unit
/// naming a binary that is not built is one that fails on first boot. Both
/// are only visible by comparing the two lists.
#[test]
fn the_units_on_disk_are_exactly_the_units_in_the_table() {
    let mut on_disk: BTreeSet<String> = std::fs::read_dir(dir())
        .expect("packaging/systemd")
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".service").map(ToOwned::to_owned)
        })
        .collect();
    let in_table: BTreeSet<String> = UNITS.iter().map(|(u, ..)| (*u).to_owned()).collect();
    assert_eq!(
        on_disk, in_table,
        "packaging/systemd and the table in this test disagree"
    );
    on_disk.clear();
}

/// Installing the units has to be enough to run a hub: a service that is
/// never enabled is one someone has to remember to start by hand.
#[test]
fn every_unit_is_wanted_by_the_boot_target() {
    for (unit, ..) in UNITS {
        let s = parse(unit);
        assert_eq!(
            one(&s, "WantedBy", unit),
            "multi-user.target",
            "{unit}.service would not start at boot"
        );
    }
}

// ---------------------------------------------------------------------------
// Broker credentials
// ---------------------------------------------------------------------------

/// Mosquitto is configured with `allow_anonymous false` (PRO-033), so every
/// service needs a token — and nothing in a unit file was giving them one.
/// A hub installed from the package came up with all five services looping on
/// "not authorised", which is the kind of failure that only appears on a real
/// installation.
///
/// `LoadCredential` is how systemd does this: it reads the file as root and
/// hands the contents to the service alone, so the token file can stay
/// readable only by Vein and no service can read another's.
#[test]
fn every_service_is_given_its_broker_token() {
    for (unit, _, _user, principal, _, _) in UNITS {
        // Vein *writes* the tokens; it does not connect as a client.
        if *unit == "tendrix-vein" {
            continue;
        }
        let s = parse(unit);
        let loaded = one(&s, "LoadCredential", unit);
        let expected = format!("mqtt:/var/lib/tendrix/vein/tokens/{principal}");
        assert_eq!(
            loaded, expected,
            "{unit}.service is not given a broker token, so it will loop on \
             'not authorised' (PRO-033)"
        );
    }
}

/// Each service is handed only its own token. Passing one file to everybody
/// would make every service able to speak as any other, and the ACL
/// (`vein::acl`) is the only thing keeping Cambium from commanding a Stem.
#[test]
fn no_two_services_are_given_the_same_token() {
    let mut seen = BTreeSet::new();
    for (unit, ..) in UNITS {
        if *unit == "tendrix-vein" {
            continue;
        }
        let s = parse(unit);
        let loaded = one(&s, "LoadCredential", unit).to_owned();
        assert!(
            seen.insert(loaded.clone()),
            "{unit}.service shares {loaded} with another service, so SAF-001's \
             per-principal ACL means nothing"
        );
    }
}

/// `ProtectSystem=strict` makes a path unwritable unless the unit asks for
/// it *and* the directory exists with the right owner — two statements in
/// two different files, which is how Vein came to be unable to write its own
/// credentials: the unit did not list `/var/lib/tendrix/vein` and postinst
/// did not create it. The service then failed on every start with
/// "Permission denied", and the other four failed as dependencies.
///
/// So the two files are compared rather than each being checked alone.
#[test]
fn postinst_creates_every_state_directory_the_units_ask_to_write() {
    let postinst = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/maintainer/postinst"),
    )
    .expect("postinst");

    for (unit, ..) in UNITS {
        let s = parse(unit);
        let writable = s
            .get("ReadWritePaths")
            .map(|v| v.join(" "))
            .unwrap_or_default();
        for path in writable.split_whitespace() {
            // Only our own state: /etc/mosquitto and /var/lib/mosquitto come
            // from the mosquitto package.
            if !path.starts_with("/var/lib/tendrix/") {
                continue;
            }
            assert!(
                postinst.contains(path),
                "{unit}.service asks to write {path}, which postinst never                  creates — the service will fail with Permission denied"
            );
        }
    }
}

/// Installing the package pulls in Debian's `mosquitto`, whose own
/// `mosquitto.service` is `WantedBy=multi-user.target` and binds 1883 — the
/// port Vein's broker needs (HUB-030). Both cannot have it, so without this
/// a freshly installed hub has two brokers fighting and `tendrix-vein`
/// restart-looping, on a machine where the obvious symptom is "the hub does
/// not work" and the cause is a service nobody installed on purpose.
///
/// `Conflicts=` is what makes systemd stop the other one rather than let
/// them race; postinst disables it so it does not start at boot at all.
#[test]
fn vein_takes_the_broker_port_from_the_packaged_mosquitto() {
    let s = parse("tendrix-vein");
    let conflicts = s.get("Conflicts").map(|v| v.join(" ")).unwrap_or_default();
    assert!(
        conflicts.contains("mosquitto.service"),
        "tendrix-vein.service does not conflict with the stock mosquitto, so \
         both will try to bind 1883: Conflicts={conflicts:?}"
    );
    let after = s.get("After").map(|v| v.join(" ")).unwrap_or_default();
    assert!(
        after.contains("mosquitto.service"),
        "tendrix-vein must be ordered after mosquitto.service for Conflicts \
         to stop it deterministically: After={after:?}"
    );
}

/// And the package has to disable it, or it comes back at the next boot and
/// the hub fails to start exactly once per reboot — the worst kind of
/// intermittent.
#[test]
fn the_package_disables_the_stock_broker_and_restores_it_on_purge() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let postinst =
        std::fs::read_to_string(root.join("packaging/maintainer/postinst")).expect("postinst");
    assert!(
        postinst.contains("disable") && postinst.contains("mosquitto.service"),
        "postinst does not disable the stock mosquitto, so it returns at boot"
    );
    // Leaving a machine with mosquitto disabled after the package is gone
    // would be taking something that was not ours to keep.
    let postrm = std::fs::read_to_string(root.join("packaging/maintainer/postrm")).expect("postrm");
    assert!(
        postrm.contains("mosquitto.service"),
        "postrm does not restore the stock mosquitto on purge"
    );
}

/// The check that would have caught the whole family at once.
///
/// Where a service keeps its state was written down twice — in its binary and
/// in its unit's `ReadWritePaths` — and the two disagreed: the binaries wrote
/// flat into `/var/lib/tendrix` while the units granted a per-service
/// subdirectory. Under `ProtectSystem=strict` that meant three services could
/// not open their databases, and Heartwood started cleanly and would have
/// failed on its first valve, because it only persists when something
/// happens.
///
/// `hub_common::paths` is now the single statement of the layout, and this
/// compares the units against it.
#[test]
fn every_file_a_service_writes_is_inside_a_path_its_unit_may_write() {
    use tendrix_hub_common::paths;

    let var = Path::new("/var/lib/tendrix");
    for (unit, _, _, _, _, _) in UNITS {
        let service = unit.strip_prefix("tendrix-").unwrap_or(unit);
        let writes = paths::writes(var, service);
        if writes.is_empty() {
            continue;
        }
        let s = parse(unit);
        let granted: Vec<String> = s
            .get("ReadWritePaths")
            .map(|v| {
                v.iter()
                    .flat_map(|s| s.split_whitespace())
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        for path in writes {
            let p = path.display().to_string();
            assert!(
                granted.iter().any(|g| p.starts_with(g.as_str())),
                "{unit}.service writes {p}, which none of its ReadWritePaths \
                 ({granted:?}) covers — the service will fail with a permission \
                 error, or worse, start cleanly and fail at the first write"
            );
        }
    }
}

/// Every stateful service in the layout has a unit, and every unit that
/// writes state is in the layout. A service missing from one side is state
/// nobody granted or a grant nobody needs.
#[test]
fn the_layout_and_the_units_describe_the_same_services() {
    use tendrix_hub_common::paths;

    let from_units: BTreeSet<String> = UNITS
        .iter()
        .map(|(u, ..)| u.strip_prefix("tendrix-").unwrap_or(u).to_owned())
        .collect();
    let from_layout: BTreeSet<String> = paths::STATEFUL.iter().map(|s| (*s).to_owned()).collect();
    assert_eq!(
        from_units, from_layout,
        "hub_common::paths::STATEFUL and the units disagree about which \
         services exist"
    );
}
