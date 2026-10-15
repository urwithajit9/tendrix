//! How a Canopy binary is invoked (CLD-006).
//!
//! Each service is one binary with two jobs: run, and check that a running
//! copy of itself is alive. Compose uses the second as the container's
//! healthcheck, which is why the address it probes matters more than it
//! looks — the server binds `0.0.0.0` so the Compose network can reach it,
//! and "connect to 0.0.0.0" is not a thing a client should be asked to do.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::net::SocketAddr;

use tendrix_canopy_common::service::{probe_target, Command};

fn parse(args: &[&str]) -> Result<Command, String> {
    Command::parse(args.iter().map(|a| (*a).to_owned()))
}

#[test]
fn no_argument_means_run() {
    assert_eq!(parse(&[]), Ok(Command::Serve));
    assert_eq!(parse(&["serve"]), Ok(Command::Serve));
}

#[test]
fn health_is_the_healthcheck() {
    assert_eq!(parse(&["health"]), Ok(Command::Health));
}

/// A typo in a compose healthcheck must not start a second copy of the
/// service inside the container every ten seconds.
#[test]
fn an_unknown_command_is_refused_and_named() {
    let err = parse(&["helth"]).expect_err("`helth` was accepted");
    assert!(
        err.contains("helth"),
        "the error does not say what was wrong: {err}"
    );
}

/// The binding address and the address to connect to are not the same
/// address. `CANOPY_ADMIN_ADDR=0.0.0.0:9100` means "listen on everything";
/// a healthcheck that passed it to `connect` would be relying on Linux
/// quietly treating it as localhost.
#[test]
fn an_unspecified_bind_address_is_probed_on_loopback() {
    let unspecified: SocketAddr = "0.0.0.0:9100".parse().unwrap();
    assert_eq!(
        probe_target(unspecified),
        "127.0.0.1:9100".parse::<SocketAddr>().unwrap()
    );

    let unspecified_v6: SocketAddr = "[::]:9100".parse().unwrap();
    assert_eq!(
        probe_target(unspecified_v6),
        "[::1]:9100".parse::<SocketAddr>().unwrap()
    );
}

/// And an address that names a host is left alone, so the same command can
/// probe another container if that is ever wanted.
#[test]
fn a_specific_address_is_probed_as_given() {
    let specific: SocketAddr = "10.1.2.3:9100".parse().unwrap();
    assert_eq!(probe_target(specific), specific);
}
