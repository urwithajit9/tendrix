//! The `.deb` and what it installs (P1-T15).
//!
//! Packaging is the part of a project nobody runs until it is in front of a
//! user, so the things that can be checked without `dpkg` are checked here:
//! that the example configuration the package ships actually loads, and that
//! the asset list and the systemd units agree about which binaries exist.
//!
//! The example configs matter more than they look. They are the first thing
//! anyone edits on a new hub, and one that does not parse — or parses and is
//! rejected by the validator — turns a first install into a debugging
//! session before the person has watered anything.

// Indexing a `toml::Value` by key is how this file reads the manifest. A
// missing key panics, which in a test is the failure being reported.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn read(relative: &str) -> String {
    let path = root().join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// The shipped examples
// ---------------------------------------------------------------------------

/// Not just "is valid TOML": `parse_site` validates, and the example has to
/// survive the validator a real hub runs on it.
#[test]
fn the_example_site_config_loads() {
    let text = read("packaging/config/site.toml.example");
    let site = tendrix_hub_common::config::parse_site(&text)
        .expect("the shipped site.toml.example does not load");
    assert_eq!(site.site_id, "home-1");
    assert!(
        site.cloud_endpoint.is_none(),
        "the example points a new hub at a cloud endpoint by default"
    );
}

#[test]
fn the_example_heartwood_config_loads() {
    let text = read("packaging/config/heartwood.toml.example");
    let setup = tendrix_hub_common::config::parse_heartwood(&text)
        .expect("the shipped heartwood.toml.example does not load");
    assert!(!setup.valves.is_empty());
    assert!(
        setup.master.is_some(),
        "the example declares a master valve supply without a master output"
    );
}

/// The example must not ship a measured flow rate. `expected_lpm` scales
/// Heartwood's flow thresholds (SAF-025), and a number copied from someone
/// else's balcony is worse than none: it would make no-flow detection
/// confidently wrong rather than absent. `trowel flow-test` is what fills it
/// in.
#[test]
fn the_example_ships_no_guessed_flow_rate() {
    let text = read("packaging/config/heartwood.toml.example");
    let setup = tendrix_hub_common::config::parse_heartwood(&text).expect("loads");
    assert!(
        setup.config.expected_lpm.is_empty(),
        "the example config guesses a flow rate: {:?}",
        setup.config.expected_lpm
    );
    assert!(
        text.contains("trowel flow-test"),
        "the example does not say how to measure it"
    );
}

/// The conservative defaults are the point of the example. Each of these was
/// a deliberate choice and a reviewer should see it change.
#[test]
fn the_example_defaults_are_the_safe_ones() {
    let text = read("packaging/config/heartwood.toml.example");
    let setup = tendrix_hub_common::config::parse_heartwood(&text).expect("loads");
    let c = &setup.config;
    assert_eq!(c.max_concurrent, 1, "the example waters two zones at once");
    assert!(
        c.max_daily_s >= c.max_run_s,
        "no run could ever complete under the example config"
    );
    assert!(c.has_flow_meter, "the example turns flow detection off");
    assert!(
        !c.guards.is_empty(),
        "the example configures no leak sensors (SAF-026)"
    );
    assert!(
        c.frost_guard_c.is_some(),
        "the example turns the frost guard off (SAF-032)"
    );
}

/// Site 1 (docs/plan/site-1-india.md) is installed by hand and then run from
/// another country, so a config that fails to load there cannot be fixed by
/// anyone on site. Each limit below is one the plan relies on; loosening it
/// should fail here and be seen in review.
#[test]
fn the_site_1_configs_load_and_keep_their_limits() {
    let site =
        tendrix_hub_common::config::parse_site(&read("packaging/config/site-1-india/site.toml"))
            .expect("site-1 site.toml does not load");
    assert_eq!(site.utc_offset_s, 19_800, "site 1 is not on IST");

    let text = read("packaging/config/site-1-india/heartwood.toml");
    let setup = tendrix_hub_common::config::parse_heartwood(&text)
        .expect("site-1 heartwood.toml does not load");
    let c = &setup.config;
    assert_eq!(c.supply, tendrix_heartwood::Supply::Pump);
    assert!(setup.master.is_some(), "a pump supply with no pump output");
    assert_eq!(c.max_concurrent, 1, "one small pump cannot feed two groups");
    assert!(c.max_run_s <= 300 && c.max_daily_s <= 600, "limits widened");
    assert!(c.max_daily_s >= c.max_run_s, "no run could ever complete");
    // Without guards SAF-026 passes vacuously: the Stem's pads are the guards.
    assert_eq!(
        c.guards,
        [tendrix_seed::SensorId(50), tendrix_seed::SensorId(51)]
    );
    // A frost guard with no air sensor refuses every run, indoors, forever.
    assert!(c.frost_guard_c.is_none());
    assert_eq!(setup.valves.len(), 2);
}

// ---------------------------------------------------------------------------
// The package
// ---------------------------------------------------------------------------

fn deb_metadata() -> toml::Value {
    let text = read("crates/hub-package/Cargo.toml");
    let parsed: toml::Value = toml::from_str(&text).expect("hub-package/Cargo.toml");
    parsed["package"]["metadata"]["deb"].clone()
}

/// The paths the package installs, as they appear on the target system.
fn installed_paths() -> Vec<String> {
    deb_metadata()["assets"]
        .as_array()
        .expect("assets is a list")
        .iter()
        .map(|a| {
            a.as_array()
                .and_then(|a| a.first())
                .and_then(toml::Value::as_str)
                .expect("an asset's source")
                .to_owned()
        })
        .collect()
}

/// Every binary a unit runs must be in the package, and the package must not
/// install a binary no unit runs. The first is a hub that fails on first
/// boot; the second is dead weight on a Pi's SD card.
#[test]
fn the_package_installs_exactly_the_binaries_the_units_run() {
    let units_dir = root().join("packaging/systemd");
    let mut wanted: BTreeSet<String> = std::fs::read_dir(&units_dir)
        .expect("packaging/systemd")
        .flatten()
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path()).ok()?;
            text.lines()
                .find_map(|l| l.strip_prefix("ExecStart=/usr/bin/"))
                .map(|b| b.trim().to_owned())
        })
        .collect();
    // The CLI has no unit — it is run by a person (spec 05 §5.7) — but it
    // has to be on the hub, because `trowel pair` is what makes the API
    // usable at all.
    wanted.insert("trowel".to_owned());

    let packaged: BTreeSet<String> = installed_paths()
        .iter()
        .filter_map(|p| {
            // `target/release/` exactly, not `../../target/release/`:
            // cargo-deb treats that literal prefix as a magic reference to
            // the workspace's build products and warns on anything else
            // containing `/target/`. Six such warnings a run is six lines of
            // noise on the one channel that reported a genuine fault — the
            // units going missing was a warning and an exit code of zero.
            p.strip_prefix("target/release/").map(ToOwned::to_owned)
        })
        .collect();

    assert_eq!(
        packaged, wanted,
        "the .deb and the systemd units disagree about which binaries exist"
    );
}

/// A package is built on someone's machine and installed on someone else's.
/// Nothing generated at runtime — a key, a token table, a database — may be
/// swept into it, the same rule `trowel bundle` follows for the same reason.
#[test]
fn the_package_ships_nothing_generated_or_secret() {
    for path in installed_paths() {
        for forbidden in [
            ".key",
            ".der",
            ".pem",
            "api-tokens",
            "passwd",
            ".db",
            "mosquitto.conf",
        ] {
            assert!(
                !path.contains(forbidden),
                "the package installs {path}, which is generated on the hub"
            );
        }
    }
}

/// cargo-deb discovers units *by name*, so one `systemd-units` entry finds
/// only `tendrix-hub.service` — which does not exist — and produces a package
/// with six binaries and nothing to run them. It warns and exits zero, so the
/// first version of this package shipped exactly that.
///
/// Hence: one entry per unit, checked against the units on disk.
#[test]
fn every_unit_has_its_own_entry_in_the_package() {
    let meta = deb_metadata();
    let entries = meta["systemd-units"]
        .as_array()
        .expect("systemd-units must be a list, one entry per unit");

    let named: BTreeSet<String> = entries
        .iter()
        .map(|e| {
            e["unit-name"]
                .as_str()
                .expect("every entry names its unit")
                .to_owned()
        })
        .collect();
    let on_disk: BTreeSet<String> = std::fs::read_dir(root().join("packaging/systemd"))
        .expect("packaging/systemd")
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_suffix(".service")
                .map(ToOwned::to_owned)
        })
        .collect();
    assert_eq!(
        named, on_disk,
        "the package's unit entries and packaging/systemd disagree, so some \
         units would not be installed"
    );
}

/// `enable` is what makes the services come up on the next boot; without it,
/// installing the package leaves a hub that does nothing and says nothing
/// about why.
#[test]
fn the_units_are_installed_and_enabled_but_not_started() {
    let meta = deb_metadata();
    for entry in meta["systemd-units"].as_array().expect("a list") {
        let name = entry["unit-name"].as_str().unwrap_or("?");
        assert_eq!(entry["enable"].as_bool(), Some(true), "{name}");
        // Not started by the installer: there is no site.toml yet, so every
        // service would fail its first start and leave a journal full of
        // errors that are not the problem. postinst says what to do instead.
        assert_eq!(
            entry["start"].as_bool(),
            Some(false),
            "{name} is started before the hub has been configured"
        );
        assert_eq!(
            entry["unit-scripts"].as_str(),
            Some("../../packaging/systemd"),
            "{name}"
        );
    }
}

/// DEC-023: Vein configures and supervises a real Mosquitto, so the package
/// is useless without it.
#[test]
fn the_package_depends_on_mosquitto() {
    let meta = deb_metadata();
    let depends = meta["depends"].as_str().expect("depends");
    assert!(
        depends.contains("mosquitto"),
        "the package does not depend on the broker it supervises: {depends}"
    );
}

/// The library dependencies are written out rather than left to cargo-deb's
/// `$auto`.
///
/// `$auto` runs `dpkg-shlibdeps`, which resolves a binary's `NEEDED` entries
/// against libraries **installed on the machine doing the packaging**. The
/// package is cross-compiled for aarch64 on an amd64 runner, where those
/// libraries do not exist — so `$auto` finds nothing, warns, and produces a
/// package that declares *no* library dependencies at all. A .deb that does
/// not say it needs libc installs cheerfully onto a system without it.
#[test]
fn the_library_dependencies_are_declared_rather_than_detected() {
    let meta = deb_metadata();
    let depends = meta["depends"].as_str().expect("depends");
    assert!(
        !depends.contains("$auto"),
        "`$auto` cannot work when cross-compiling: dpkg-shlibdeps looks for \
         aarch64 libraries on an amd64 runner, finds none, and silently \
         yields a package with no library dependencies — {depends}"
    );
    for lib in ["libc6", "libgcc-s1"] {
        assert!(
            depends.contains(lib),
            "a Rust binary needs {lib} and the package does not say so: {depends}"
        );
    }
}

/// cargo-deb strips with the **host's** `strip`, which cannot read an
/// aarch64 ELF and fails the build outright. rustc can, because it knows the
/// target — so the profile does it and cargo-deb is told not to.
///
/// `symbols`, which is what cargo-deb did before. The release profile sets
/// no `debug`, so `strip = "debuginfo"` removes nothing and leaves the symbol
/// table — two megabytes of package for no benefit, since a hub's postmortem
/// comes from what its services log, not from a backtrace.
#[test]
fn the_release_profile_strips_rather_than_the_packager() {
    let text = read("Cargo.toml");
    let parsed: toml::Value = toml::from_str(&text).expect("workspace manifest");
    let strip = parsed["profile"]["release"]["strip"]
        .as_str()
        .expect("[profile.release] strip");
    assert_eq!(
        strip, "symbols",
        "the release profile must strip, or packaging for another \
         architecture fails on the host's strip not understanding the ELF"
    );

    // And the Makefile has to actually pass --no-strip, or cargo-deb tries
    // anyway and the profile setting changes nothing.
    let makefile = read("Makefile");
    let deb_targets: Vec<&str> = makefile
        .lines()
        .filter(|l| l.contains("cargo deb") || l.contains("$(CARGO) deb"))
        .collect();
    assert!(
        !deb_targets.is_empty(),
        "no cargo deb invocation in the Makefile"
    );
    for line in deb_targets {
        assert!(
            line.contains("--no-strip"),
            "`{}` lets cargo-deb strip, which fails for a foreign architecture",
            line.trim()
        );
    }
}

// ---------------------------------------------------------------------------
// Maintainer scripts
// ---------------------------------------------------------------------------

/// dpkg runs `postinst` again on every upgrade, so anything it does must be
/// safe to do twice. These are the three that would fail the second time if
/// written carelessly.
#[test]
fn the_postinst_is_idempotent() {
    let text = read("packaging/maintainer/postinst");
    assert!(
        text.contains("getent passwd") && text.contains("getent group"),
        "postinst creates users without checking whether they exist"
    );
    assert!(
        text.contains("mkdir -p"),
        "postinst creates directories without -p"
    );
    assert!(
        text.contains("set -e"),
        "postinst continues after a failure"
    );
}

/// Every service gets its own user, and the postinst has to create all of
/// them — a unit with `User=` naming a user that does not exist fails to
/// start with an error that does not mention the user.
#[test]
fn the_postinst_creates_every_user_the_units_name() {
    let postinst = read("packaging/maintainer/postinst");
    let units_dir = root().join("packaging/systemd");
    for entry in std::fs::read_dir(&units_dir).expect("units").flatten() {
        let text = std::fs::read_to_string(entry.path()).expect("unit");
        let Some(user) = text.lines().find_map(|l| l.strip_prefix("User=")) else {
            continue;
        };
        let user = user.trim();
        assert!(
            postinst.contains(user),
            "{} runs as {user}, which postinst never creates",
            entry.file_name().to_string_lossy()
        );
    }
}

/// A purge that deleted `/var/lib/tendrix` would throw away a garden's
/// history and Heartwood's saved safety state — and a reinstall would then
/// start a hub that has forgotten it was locked out (HUB-012). That is a
/// decision for the person, not for a package manager.
#[test]
fn a_purge_does_not_delete_the_gardens_history() {
    let text = read("packaging/maintainer/postrm");
    assert!(
        !text.contains("rm -rf /var/lib/tendrix") && !text.contains("rm -r /var/lib/tendrix"),
        "postrm deletes the garden's history on purge"
    );
    assert!(
        text.contains("purge"),
        "postrm does not say what it leaves behind"
    );
}
