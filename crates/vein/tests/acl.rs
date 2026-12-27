//! Vein's access rules (P1-T07, PRO-030…033).
//!
//! These are not ordinary tests. `docs/plan/traceability.md` maps **SAF-001**
//! ("no valve opens except through Heartwood") to "Vein ACL tests (P1-T07)", and
//! this file is that entry. The architecture's central safety claim is that
//! Cambium, the app and the cloud can only *ask* — the broker is what makes that
//! true at runtime rather than by convention.
//!
//! What is checked here is the **model**: `Acl::allows`, a reimplementation of
//! Mosquitto's matching rules. `tests/enforcement.rs` then cross-checks the real
//! broker against this model on a matrix of principals and topics, so the model
//! cannot quietly drift from what is actually enforced.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_hub_common::Topics;
use tendrix_vein::acl::{Access, Acl, Principal, Service};

const SITE: &str = "home-1";

fn topics() -> Topics {
    Topics::new(SITE).expect("site id")
}

fn acl() -> Acl {
    Acl::for_site(SITE).expect("site id")
}

fn service(s: Service) -> Principal {
    Principal::Service(s)
}

fn device(id: &str) -> Principal {
    Principal::Device(id.to_owned())
}

#[track_caller]
fn denied(who: &Principal, topic: &str, access: Access) {
    assert!(
        !acl().allows(who, topic, access),
        "{who:?} must NOT be allowed to {access:?} {topic}"
    );
}

#[track_caller]
fn allowed(who: &Principal, topic: &str, access: Access) {
    assert!(
        acl().allows(who, topic, access),
        "{who:?} must be allowed to {access:?} {topic}"
    );
}

// ---------------------------------------------------------------------------
// PRO-030 — only Heartwood may publish to dev/+/cmd, hub/action, hub/safety/state
//
// The first of these is the one SAF-001 rests on: dev/<stem>/cmd is the topic a
// Stem obeys. Anything that can publish there can open a valve without
// Heartwood's knowledge, and every limit in Heartwood becomes advisory.
// ---------------------------------------------------------------------------

/// Every service except Heartwood.
///
/// Derived from [`Service::all`] rather than written out, so a service added
/// later is checked against SAF-001 without anyone remembering to add it
/// here. A hand-written list is how an unchecked principal gets in.
fn everyone_but_heartwood() -> impl Iterator<Item = Service> {
    Service::all()
        .into_iter()
        .filter(|s| *s != Service::Heartwood)
}

/// `all()` has to actually be all of them, or the lists above quietly shrink.
///
/// The match is exhaustive: a new variant stops this compiling until it is
/// named, and the count stops it passing until `ALL` carries it too.
#[test]
fn the_service_list_is_complete() {
    for s in Service::all() {
        let named = match s {
            Service::Heartwood
            | Service::Cambium
            | Service::Rings
            | Service::Pollen
            | Service::HubApi
            | Service::Graft
            | Service::Radio
            | Service::Trowel => true,
        };
        assert!(named, "{s:?}");
    }
    assert_eq!(
        Service::all().len(),
        8,
        "a service was added to the enum but not to Service::all()"
    );
}

/// The installer's CLI asks Cambium and reads; it never actuates and never
/// clears a lockout (that needs the app's checklist, SAF-021).
#[test]
fn trowel_may_ask_cambium_and_nothing_else() {
    let t = topics();
    let trowel = service(Service::Trowel);
    allowed(&trowel, &t.cambium_cmd(), Access::Write);
    for topic in [
        t.hub_cmd(),
        t.hub_action(),
        t.safety_state(),
        t.device_cmd("stem-7c21"),
        t.notify(),
    ] {
        denied(&trowel, &topic, Access::Write);
    }
    for topic in [t.hub_action(), t.safety_state(), t.notify()] {
        allowed(&trowel, &topic, Access::Read);
    }
}

#[test]
fn only_heartwood_may_command_a_stem() {
    let t = topics();
    let valve_cmd = t.device_cmd("stem-7c21");

    allowed(&service(Service::Heartwood), &valve_cmd, Access::Write);

    for other in everyone_but_heartwood() {
        denied(&service(other), &valve_cmd, Access::Write);
    }
    // Nor may a device — including the Stem that receives them.
    denied(&device("stem-7c21"), &valve_cmd, Access::Write);
    denied(&device("root-3f9a"), &valve_cmd, Access::Write);
}

/// The wildcard form must be refused too, or a client could subscribe-and-publish
/// its way around a per-device rule.
#[test]
fn no_one_but_heartwood_may_write_any_device_cmd_topic() {
    let t = topics();
    for topic in [
        t.device_cmd("stem-7c21"),
        t.device_cmd("stem-0000"),
        t.device_cmd("anything"),
        format!("{}/dev/+/cmd", t.prefix()),
    ] {
        for other in everyone_but_heartwood() {
            denied(&service(other), &topic, Access::Write);
        }
    }
}

#[test]
fn only_heartwood_may_publish_actions_and_safety_state() {
    let t = topics();
    for topic in [t.hub_action(), t.safety_state()] {
        allowed(&service(Service::Heartwood), &topic, Access::Write);
        for other in everyone_but_heartwood() {
            denied(&service(other), &topic, Access::Write);
        }
    }
}

/// An outcome is what a person is told about their command, so only the two
/// services that settle commands may state one — least of all Pollen, which
/// would then be able to answer itself (PRO-034).
#[test]
fn only_the_services_that_settle_a_command_may_report_its_outcome() {
    let t = topics();
    for s in [Service::Heartwood, Service::Cambium] {
        allowed(&service(s), &t.outcome(), Access::Write);
    }
    for s in everyone_but_heartwood().filter(|s| *s != Service::Cambium) {
        denied(&service(s), &t.outcome(), Access::Write);
    }
    denied(&device("stem-7c21"), &t.outcome(), Access::Write);
    for s in [Service::Pollen, Service::HubApi] {
        allowed(&service(s), &t.outcome(), Access::Read);
    }
}

/// Reading them is fine and necessary: Cambium keeps its view of the garden in
/// sync from Heartwood's actions (spec 02 §2.4).
#[test]
fn actions_are_readable_by_the_services_that_need_them() {
    let t = topics();
    for s in [
        Service::Cambium,
        Service::Rings,
        Service::Pollen,
        Service::HubApi,
    ] {
        allowed(&service(s), &t.hub_action(), Access::Read);
    }
}

// ---------------------------------------------------------------------------
// PRO-031 — devices may publish only to their own dev/<own_id>/… topics, and
// subscribe only to their own dev/<own_id>/cmd
// ---------------------------------------------------------------------------

#[test]
fn a_device_may_use_only_its_own_topics() {
    let t = topics();
    let me = device("root-3f9a");

    allowed(&me, &t.device_telemetry("root-3f9a"), Access::Write);
    allowed(&me, &t.device_info("root-3f9a"), Access::Write);
    allowed(&me, &t.device_ack("root-3f9a"), Access::Write);
    allowed(&me, &t.device_cmd("root-3f9a"), Access::Read);

    // Another device's topics are off limits in both directions. A compromised
    // Root must not be able to forge a Guard's "leak sensor dry" report, which
    // is a step towards clearing a lockout (spec 09 threat model).
    for topic in [
        t.device_telemetry("guard-01"),
        t.device_info("guard-01"),
        t.device_ack("stem-7c21"),
    ] {
        denied(&me, &topic, Access::Write);
        denied(&me, &topic, Access::Read);
    }
    denied(&me, &t.device_cmd("stem-7c21"), Access::Read);
}

/// A device has no business on the hub's internal topics at all.
#[test]
fn a_device_cannot_touch_hub_topics() {
    let t = topics();
    let me = device("stem-7c21");
    for topic in [
        t.hub_cmd(),
        t.hub_action(),
        t.cambium_cmd(),
        t.cambium_heartbeat(),
        t.notify(),
        t.weather(),
        t.safety_state(),
        t.zone_state(tendrix_seed::ZoneId(1)),
    ] {
        denied(&me, &topic, Access::Write);
        denied(&me, &topic, Access::Read);
    }
}

/// A device id is substituted into the rule, so an id containing a wildcard
/// would widen its own permissions. Those ids are refused when the ACL is built.
#[test]
fn a_device_id_containing_a_wildcard_is_refused() {
    for bad in ["+", "#", "dev/+", "root/../stem", ""] {
        assert!(
            Acl::for_site(SITE)
                .expect("site")
                .device_rules(bad)
                .is_err(),
            "device id {bad:?} must be refused"
        );
    }
    assert!(Acl::for_site(SITE)
        .expect("site")
        .device_rules("root-3f9a")
        .is_ok());
}

// ---------------------------------------------------------------------------
// PRO-032 — Pollen and hub-api may publish to hub/cmd and hub/cambium/cmd,
// never to dev/+/cmd
//
// HUB-055 states the Pollen half separately, which is the point: a compromised
// Canopy must not be able to reach a valve directly. It can ask, and Heartwood
// still applies every limit (SAF-033).
// ---------------------------------------------------------------------------

#[test]
fn pollen_and_hub_api_may_ask_but_not_actuate() {
    let t = topics();
    for s in [Service::Pollen, Service::HubApi] {
        allowed(&service(s), &t.hub_cmd(), Access::Write);
        allowed(&service(s), &t.cambium_cmd(), Access::Write);
        denied(&service(s), &t.device_cmd("stem-7c21"), Access::Write);
    }
}

/// HUB-055 names the wildcard, not a device id: **Pollen has no ACL
/// permission to publish to `dev/+/cmd`**.
///
/// Worth its own test because it is a different question from the one
/// above. Denying `dev/stem-7c21/cmd` shows a literal rule does not match
/// a literal topic; this shows Pollen cannot widen its reach by asking
/// for every device at once. A matcher that treated the request's `+` as
/// an ordinary character would pass the first and fail this.
#[test]
fn pollen_cannot_publish_to_every_device_at_once() {
    let t = topics();
    let any_device_cmd = format!("{}/dev/+/cmd", t.prefix());
    denied(&service(Service::Pollen), &any_device_cmd, Access::Write);
    denied(&service(Service::Pollen), &any_device_cmd, Access::Read);

    // Nor by the other two spellings of "everything".
    for reach in ["#", &format!("{}/dev/#", t.prefix())] {
        denied(&service(Service::Pollen), reach, Access::Write);
    }

    // And the gate: Pollen *can* publish somewhere, so the refusals above
    // are about the topic and not about Pollen being locked out entirely.
    allowed(&service(Service::Pollen), &t.hub_cmd(), Access::Write);
}

#[test]
fn the_services_that_may_ask_heartwood_are_exactly_those_in_the_spec() {
    let t = topics();
    // Spec 06 §6.2: hub/cmd publishers are Cambium, hub-api and Pollen.
    for s in [Service::Cambium, Service::HubApi, Service::Pollen] {
        allowed(&service(s), &t.hub_cmd(), Access::Write);
    }
    for s in [Service::Rings, Service::Graft, Service::Radio] {
        denied(&service(s), &t.hub_cmd(), Access::Write);
    }
    // Only Heartwood reads them.
    allowed(&service(Service::Heartwood), &t.hub_cmd(), Access::Read);
}

/// HUB-081: control through Graft goes to Cambium, never straight to Heartwood
/// or a device.
#[test]
fn graft_may_only_reach_cambium() {
    let t = topics();
    let g = service(Service::Graft);
    allowed(&g, &t.cambium_cmd(), Access::Write);
    denied(&g, &t.hub_cmd(), Access::Write);
    denied(&g, &t.device_cmd("stem-7c21"), Access::Write);
}

/// Rings only ever listens (HUB-040).
#[test]
fn rings_never_writes_anything() {
    let t = topics();
    let r = service(Service::Rings);
    for topic in [
        t.hub_cmd(),
        t.hub_action(),
        t.cambium_cmd(),
        t.notify(),
        t.weather(),
        t.safety_state(),
        t.device_cmd("stem-7c21"),
        t.device_telemetry("root-1"),
    ] {
        denied(&r, &topic, Access::Write);
    }
    allowed(&r, &t.device_telemetry("root-1"), Access::Read);
    allowed(&r, &t.hub_action(), Access::Read);
    allowed(&r, &t.notify(), Access::Read);
}

// ---------------------------------------------------------------------------
// Site isolation
// ---------------------------------------------------------------------------

/// Every rule is scoped to this site's prefix. A topic under another site's
/// prefix is not this hub's business even for a fully trusted service.
#[test]
fn no_principal_may_reach_another_sites_topics() {
    let foreign = "tendrix/other-site/hub/cmd";
    let foreign_cmd = "tendrix/other-site/dev/stem-7c21/cmd";
    for who in [
        service(Service::Heartwood),
        service(Service::Cambium),
        service(Service::Pollen),
        device("root-3f9a"),
    ] {
        denied(&who, foreign, Access::Write);
        denied(&who, foreign, Access::Read);
        denied(&who, foreign_cmd, Access::Write);
    }
}

/// A `#` at the root would hand a client the whole broker.
#[test]
fn nobody_may_subscribe_to_everything() {
    for who in [
        service(Service::Heartwood),
        service(Service::Rings),
        service(Service::Pollen),
        device("root-3f9a"),
    ] {
        for topic in ["#", "tendrix/#", "tendrix/home-1/#", "$SYS/#"] {
            denied(&who, topic, Access::Read);
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Rules must never be emitted before the first `user`/`pattern` line: in a
/// Mosquitto ACL file, a bare `topic` line at the top of the file applies to
/// **every** client, anonymous included.
#[test]
fn the_service_acl_file_has_no_rules_outside_a_user_block() {
    let rendered = acl().services_acl_file();
    let mut seen_user = false;
    for line in rendered.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with("user ") {
            seen_user = true;
            continue;
        }
        assert!(
            seen_user,
            "rule outside a user block would apply to every client: {line:?}"
        );
        assert!(
            line.starts_with("topic "),
            "unexpected line in the service ACL: {line:?}"
        );
    }
    assert!(seen_user, "the service ACL has no rules at all");
}

/// The device file uses `pattern` so each device is confined to its own id, and
/// must contain no `user` blocks: a per-user rule there would apply to whichever
/// device presented that name.
#[test]
fn the_device_acl_file_is_pattern_only_and_substitutes_the_identity() {
    let rendered = acl().devices_acl_file();
    for line in rendered.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        assert!(
            line.starts_with("pattern "),
            "the device ACL must be pattern-only, found: {line:?}"
        );
    }
    assert!(
        rendered.contains("%u"),
        "device rules must substitute the authenticated identity"
    );
    assert!(
        rendered.contains(&format!("tendrix/{SITE}/dev/%u/telemetry")),
        "missing the per-device telemetry rule:\n{rendered}"
    );
    assert!(
        !rendered.contains("dev/+/"),
        "a wildcard in the device ACL would let one device reach another's topics"
    );
}

/// `dev/+/cmd` must appear as writable for exactly one user in the whole file.
#[test]
fn exactly_one_user_may_write_device_commands() {
    let rendered = acl().services_acl_file();
    let mut current: Option<String> = None;
    let mut writers = Vec::new();
    for line in rendered.lines() {
        let line = line.trim();
        if let Some(u) = line.strip_prefix("user ") {
            current = Some(u.to_owned());
        } else if let Some(rule) = line.strip_prefix("topic write ") {
            if rule.contains("/dev/") && rule.ends_with("/cmd") {
                writers.push(current.clone().unwrap_or_default());
            }
        } else if let Some(rule) = line.strip_prefix("topic readwrite ") {
            if rule.contains("/dev/") && rule.ends_with("/cmd") {
                writers.push(current.clone().unwrap_or_default());
            }
        }
    }
    assert_eq!(
        writers,
        vec!["heartwood".to_owned()],
        "dev/+/cmd writers in the generated ACL"
    );
}
