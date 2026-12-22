//! Loading and validating the hub's on-disk configuration (P1-T06, spec 05).
//!
//! `/etc/tendrix/heartwood.toml` is written by Trowel and hub-api and read by
//! `heartwood-svc`, which means a person or an API call can put anything in it.
//! Spec 05 §5.1 says it is "validated on load", and that validation is the only
//! thing standing between a typo and a safety limit that does not mean what it
//! says. A config that is merely *parsed* is not enough: `max_daily_s` below
//! `max_run_s` is syntactically fine and silently caps every run short.
//!
//! Errors must name the field. A hub that refuses to start needs to say why in a
//! way the person editing the file can act on.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_heartwood::Supply;
use tendrix_hub_common::config::{self, ConfigError};
use tendrix_seed::time::MINUTE;
use tendrix_seed::{SensorId, ValveId};

/// The exact example from spec 05 §5.1, which must load as written.
const SPEC_EXAMPLE: &str = r#"
utc_offset_s = 32400
supply = "mains_master"
has_flow_meter = true
meter_min_lpm = 0.1
max_run_s = 900
max_daily_s = 3600
max_concurrent = 1
close_verify_s = 60
frost_guard_c = 2.0

[[valve]]
id = 1
stem = "stem-7c21"
output = 1
expected_lpm = 0.27

[master]
stem = "stem-7c21"
output = 7
"#;

#[track_caller]
fn invalid_field(toml: &str) -> String {
    match config::parse_heartwood(toml) {
        Err(ConfigError::Invalid { field, .. }) => field,
        Err(other) => panic!("expected an Invalid error, got {other:?}"),
        Ok(_) => panic!("expected this config to be rejected"),
    }
}

// ---------------------------------------------------------------------------
// heartwood.toml
// ---------------------------------------------------------------------------

#[test]
fn the_spec_example_loads() {
    let setup = config::parse_heartwood(SPEC_EXAMPLE).expect("spec 05 §5.1 example must load");

    assert_eq!(setup.config.utc_offset_s, 9 * 3600);
    assert_eq!(
        setup.config.supply,
        Supply::Mains {
            has_master_valve: true
        }
    );
    assert!(setup.config.has_flow_meter);
    assert_eq!(setup.config.max_run_s, 15 * MINUTE);
    assert_eq!(setup.config.max_daily_s, 60 * MINUTE);
    assert_eq!(setup.config.max_concurrent, 1);
    assert_eq!(setup.config.close_verify_s, MINUTE);
    assert_eq!(setup.config.frost_guard_c, Some(2.0));
    assert_eq!(setup.config.valves, vec![ValveId(1)]);
    assert_eq!(
        setup.config.expected_lpm.get(&ValveId(1)),
        Some(&0.27),
        "expected flow drives every SAF-025 threshold"
    );

    // The wiring the valve driver needs (HUB-005, HUB-006) is not part of
    // heartwood::Config, so it comes back alongside it.
    assert_eq!(setup.valves.len(), 1);
    assert_eq!(setup.valves[0].valve, ValveId(1));
    assert_eq!(setup.valves[0].stem, "stem-7c21");
    assert_eq!(setup.valves[0].output, 1);
    let master = setup
        .master
        .expect("mains_master must yield a master output");
    assert_eq!(master.stem, "stem-7c21");
    assert_eq!(master.output, 7);
}

#[test]
fn omitted_values_fall_back_to_the_library_defaults() {
    let setup = config::parse_heartwood(
        r#"
        supply = "pump"
        [[valve]]
        id = 1
        stem = "stem-1"
        output = 1
        [master]
        stem = "stem-1"
        output = 7
        "#,
    )
    .expect("a minimal config must load");

    let defaults = tendrix_heartwood::Config::new(vec![ValveId(1)], Supply::Pump);
    assert_eq!(setup.config.max_run_s, defaults.max_run_s);
    assert_eq!(setup.config.max_daily_s, defaults.max_daily_s);
    assert_eq!(setup.config.tank_min_pct, defaults.tank_min_pct);
    assert_eq!(setup.config.guard_timeout_s, defaults.guard_timeout_s);
    assert_eq!(
        setup.config.frost_guard_c, None,
        "the frost guard is off unless the site asks for it"
    );
}

#[test]
fn every_supply_kind_is_understood() {
    for (text, expected) in [
        (
            "mains_master",
            Supply::Mains {
                has_master_valve: true,
            },
        ),
        (
            "mains",
            Supply::Mains {
                has_master_valve: false,
            },
        ),
        ("pump", Supply::Pump),
    ] {
        // Both mains_master and pump drive a supply output (HUB-006); plain
        // mains has nothing to switch.
        let master = if text == "mains" {
            ""
        } else {
            "[master]\nstem = \"s\"\noutput = 7\n"
        };
        let toml =
            format!("supply = \"{text}\"\n[[valve]]\nid = 1\nstem = \"s\"\noutput = 1\n{master}");
        let setup = config::parse_heartwood(&toml).expect("supply kind must load");
        assert_eq!(setup.config.supply, expected, "supply = {text}");
    }
    assert_eq!(
        invalid_field("supply = \"garden hose\"\n[[valve]]\nid = 1\nstem = \"s\"\noutput = 1\n"),
        "supply"
    );
}

#[test]
fn guards_are_read_as_sensor_ids() {
    let setup = config::parse_heartwood(
        r#"
        supply = "mains"
        guards = [50, 51]
        [[valve]]
        id = 1
        stem = "s"
        output = 1
        "#,
    )
    .expect("guards must load");
    assert_eq!(setup.config.guards, vec![SensorId(50), SensorId(51)]);
}

// --- the validation that actually protects something ------------------------

/// `max_daily_s` below `max_run_s` parses fine and quietly truncates every run.
#[test]
fn a_daily_budget_below_one_run_is_rejected() {
    assert_eq!(
        invalid_field(
            r#"
            supply = "mains"
            max_run_s = 900
            max_daily_s = 600
            [[valve]]
            id = 1
            stem = "s"
            output = 1
            "#,
        ),
        "max_daily_s"
    );
}

#[test]
fn a_zero_limit_that_would_block_all_watering_is_rejected() {
    for (field, line) in [
        ("max_run_s", "max_run_s = 0"),
        ("max_daily_s", "max_daily_s = 0"),
        ("max_concurrent", "max_concurrent = 0"),
    ] {
        let toml =
            format!("supply = \"mains\"\n{line}\n[[valve]]\nid = 1\nstem = \"s\"\noutput = 1\n");
        assert_eq!(invalid_field(&toml), field, "for {line}");
    }
}

/// A site with no valves cannot water anything, which is a configuration
/// mistake rather than a valid choice.
#[test]
fn a_site_with_no_valves_is_rejected() {
    assert_eq!(invalid_field("supply = \"mains\"\n"), "valve");
}

#[test]
fn duplicate_valve_ids_are_rejected() {
    assert_eq!(
        invalid_field(
            r#"
            supply = "mains"
            [[valve]]
            id = 1
            stem = "s"
            output = 1
            [[valve]]
            id = 1
            stem = "s"
            output = 2
            "#,
        ),
        "valve.id"
    );
}

/// Two valves on the same Stem output means one of them is wired wrong, and
/// closing one would appear to close the other.
#[test]
fn two_valves_on_the_same_stem_output_are_rejected() {
    assert_eq!(
        invalid_field(
            r#"
            supply = "mains"
            [[valve]]
            id = 1
            stem = "stem-a"
            output = 3
            [[valve]]
            id = 2
            stem = "stem-a"
            output = 3
            "#,
        ),
        "valve.output"
    );
}

/// The master valve must not share an output with a zone valve: opening the
/// zone would open the supply and close verification (DEC-017) could never work.
#[test]
fn a_master_sharing_a_zone_output_is_rejected() {
    assert_eq!(
        invalid_field(
            r#"
            supply = "mains_master"
            [[valve]]
            id = 1
            stem = "stem-a"
            output = 1
            [master]
            stem = "stem-a"
            output = 1
            "#,
        ),
        "master.output"
    );
}

/// HUB-006: the supply driver maps `SupplyOn`/`SupplyOff` to the master valve
/// output on mains, or the **pump output** on a pump site. A pump site that does
/// not say which output drives the pump cannot start it at all, which would make
/// SAF-005 (supply on before the first valve opens) unimplementable.
///
/// The section is called `[master]` because spec 05 §5.1 calls it that; on a pump
/// site it is the pump output.
#[test]
fn a_pump_site_without_a_supply_output_is_rejected() {
    assert_eq!(
        invalid_field(
            r#"
            supply = "pump"
            [[valve]]
            id = 1
            stem = "s"
            output = 1
            "#,
        ),
        "master"
    );
}

/// Plain `mains` has no supply output to switch, so it must load without one.
#[test]
fn plain_mains_needs_no_supply_output() {
    let setup = config::parse_heartwood(
        r#"
        supply = "mains"
        [[valve]]
        id = 1
        stem = "s"
        output = 1
        "#,
    )
    .expect("mains without a master valve is a valid site");
    assert_eq!(setup.master, None);
}

/// `mains_master` promises a master valve; without the wiring, Heartwood would
/// believe it can stop a stuck zone valve when it cannot.
#[test]
fn mains_master_without_a_master_section_is_rejected() {
    assert_eq!(
        invalid_field(
            r#"
            supply = "mains_master"
            [[valve]]
            id = 1
            stem = "s"
            output = 1
            "#,
        ),
        "master"
    );
}

#[test]
fn a_negative_or_absurd_expected_flow_is_rejected() {
    for value in ["-1.0", "0.0"] {
        let toml = format!(
            "supply = \"mains\"\n[[valve]]\nid = 1\nstem = \"s\"\noutput = 1\nexpected_lpm = {value}\n"
        );
        assert_eq!(invalid_field(&toml), "valve.expected_lpm", "for {value}");
    }
}

#[test]
fn an_impossible_utc_offset_is_rejected() {
    for value in ["-90000", "90000"] {
        let toml = format!(
            "supply = \"mains\"\nutc_offset_s = {value}\n[[valve]]\nid = 1\nstem = \"s\"\noutput = 1\n"
        );
        assert_eq!(invalid_field(&toml), "utc_offset_s", "for {value}");
    }
}

#[test]
fn a_tank_minimum_outside_zero_to_one_hundred_is_rejected() {
    let toml = "supply = \"pump\"\ntank_min_pct = 140.0\n\
         [[valve]]\nid = 1\nstem = \"s\"\noutput = 1\n\
         [master]\nstem = \"s\"\noutput = 7\n";
    assert_eq!(invalid_field(toml), "tank_min_pct");
}

#[test]
fn broken_toml_is_a_syntax_error_not_a_validation_error() {
    match config::parse_heartwood("supply = \"mains\"\n[[valve]\nid = 1\n") {
        Err(ConfigError::Syntax { .. }) => {}
        other => panic!("expected a syntax error, got {other:?}"),
    }
}

/// Whatever goes wrong, the message must name the field so the person editing
/// the file can find it.
#[test]
fn error_messages_name_the_field() {
    let err = config::parse_heartwood(
        "supply = \"mains\"\nmax_run_s = 0\n[[valve]]\nid = 1\nstem = \"s\"\noutput = 1\n",
    )
    .expect_err("must fail");
    let text = err.to_string();
    assert!(
        text.contains("max_run_s"),
        "message does not name the field: {text}"
    );
}

// ---------------------------------------------------------------------------
// site.toml
// ---------------------------------------------------------------------------

#[test]
fn a_site_config_loads() {
    let site = config::parse_site(
        r#"
        site_id = "home-1"
        name = "Balcony"
        lat = 35.6762
        lon = 139.6503
        utc_offset_s = 32400
        cloud_endpoint = "mqtts://canopy.example.com:8883"
        "#,
    )
    .expect("site config must load");
    assert_eq!(site.site_id, "home-1");
    assert_eq!(site.name, "Balcony");
    assert_eq!(site.utc_offset_s, 9 * 3600);
    assert_eq!(
        site.cloud_endpoint.as_deref(),
        Some("mqtts://canopy.example.com:8883")
    );
}

/// The cloud is optional: a Garden site works fully offline (PRD-021, NFR-004).
#[test]
fn a_site_without_a_cloud_endpoint_loads() {
    let site = config::parse_site(
        r#"
        site_id = "home-1"
        name = "Balcony"
        lat = 35.7
        lon = 139.7
        utc_offset_s = 0
        "#,
    )
    .expect("the cloud endpoint is optional");
    assert_eq!(site.cloud_endpoint, None);
}

/// `site_id` becomes part of every MQTT topic, so a wildcard or separator in it
/// would let one site publish into another's topic space.
#[test]
fn a_site_id_that_would_break_topics_is_rejected() {
    for bad in ["", "home/1", "home+1", "home#1", "home 1"] {
        let toml =
            format!("site_id = \"{bad}\"\nname = \"x\"\nlat = 0.0\nlon = 0.0\nutc_offset_s = 0\n");
        match config::parse_site(&toml) {
            Err(ConfigError::Invalid { field, .. }) => assert_eq!(field, "site_id", "for {bad:?}"),
            other => panic!("site_id {bad:?} was accepted: {other:?}"),
        }
    }
}

#[test]
fn coordinates_off_the_planet_are_rejected() {
    for (field, lat, lon) in [("lat", "91.0", "0.0"), ("lon", "0.0", "181.0")] {
        let toml =
            format!("site_id = \"s\"\nname = \"x\"\nlat = {lat}\nlon = {lon}\nutc_offset_s = 0\n");
        match config::parse_site(&toml) {
            Err(ConfigError::Invalid { field: f, .. }) => assert_eq!(f, field),
            other => panic!("expected {field} to be rejected: {other:?}"),
        }
    }
}

#[test]
fn loading_a_missing_file_says_which_file() {
    let err = config::load_site(std::path::Path::new("/nonexistent/tendrix/site.toml"))
        .expect_err("must fail");
    assert!(
        matches!(err, ConfigError::Io { .. }),
        "expected an Io error, got {err:?}"
    );
    assert!(err.to_string().contains("site.toml"), "{err}");
}

#[test]
fn loading_from_disk_works() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("heartwood.toml");
    std::fs::write(&path, SPEC_EXAMPLE).expect("write");
    let setup = config::load_heartwood(&path).expect("load from disk");
    assert_eq!(setup.config.valves, vec![ValveId(1)]);
}

// ---------------------------------------------------------------------------
// canopy.toml (P3-T08b, HUB-050, CLD-003)
// ---------------------------------------------------------------------------

mod canopy {
    use tendrix_hub_common::config::{load_canopy, CanopyConfig};

    const KEY: &str = "959d9ba912fb3257166dad9ca163804540948de95819653a47924930391c9342";

    fn written(body: &str) -> Result<CanopyConfig, tendrix_hub_common::config::ConfigError> {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("canopy.toml");
        std::fs::write(&path, body).expect("write");
        load_canopy(&path)
    }

    fn good() -> String {
        format!(
            "endpoint = \"canopy.example.test:8883\"\n\
             site_id = \"7c21aa10-0000-4000-8000-000000000001\"\n\
             device_id = \"hub-3f9a\"\n\
             command_key = \"{KEY}\"\n"
        )
    }

    #[test]
    fn a_complete_file_loads() {
        let c = written(&good()).expect("a valid canopy.toml");
        assert_eq!(c.host(), "canopy.example.test");
        assert_eq!(c.port(), 8883);
        assert_eq!(c.device_id, "hub-3f9a");
    }

    /// CLD-003: the hub pins the key at enrolment and acts on nothing
    /// else. A key that is not a key would be found at the first
    /// command — which is the worst moment to find it, because the
    /// command is the one somebody is waiting on.
    #[test]
    fn a_command_key_that_is_not_an_ed25519_key_is_refused() {
        for bad in ["", "not-hex", &KEY[..62], &format!("{KEY}00")] {
            let body = good().replace(KEY, bad);
            assert!(
                written(&body).is_err(),
                "accepted a command key of {} characters",
                bad.len()
            );
        }
    }

    #[test]
    fn an_endpoint_without_a_port_is_refused() {
        let body = good().replace("canopy.example.test:8883", "canopy.example.test");
        assert!(written(&body).is_err(), "a port is not optional");
    }

    #[test]
    fn an_endpoint_with_no_host_is_refused() {
        let body = good().replace("canopy.example.test:8883", ":8883");
        assert!(written(&body).is_err());
    }

    /// The site id goes straight into every MQTT topic.
    #[test]
    fn a_site_id_that_would_change_the_topic_is_refused() {
        for bad in ["", "a/b", "a+b", "a#b", "with space"] {
            let body = good().replace("7c21aa10-0000-4000-8000-000000000001", bad);
            assert!(written(&body).is_err(), "accepted a site id of {bad:?}");
        }
    }

    #[test]
    fn a_device_id_that_would_change_the_connect_is_refused() {
        for bad in ["", "a/b", "a+b"] {
            let body = good().replace("hub-3f9a", bad);
            assert!(written(&body).is_err(), "accepted a device id of {bad:?}");
        }
    }

    /// A hub that has not enrolled has no file, and that is not an
    /// error anybody needs to see — it is the documented state of a
    /// site that never talks to Canopy (PRD-021).
    #[test]
    fn a_missing_file_is_distinguishable_from_a_broken_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = load_canopy(&dir.path().join("nothing.toml"));
        assert!(matches!(
            missing,
            Err(tendrix_hub_common::config::ConfigError::Io { .. })
        ));
    }

    #[test]
    fn an_unknown_field_is_refused_rather_than_ignored() {
        let body = format!("{}\nupload_everything = true\n", good());
        assert!(
            written(&body).is_err(),
            "a typo in a key must not be silently dropped"
        );
    }
}
