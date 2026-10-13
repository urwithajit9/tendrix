//! An in-process MQTT broker for the integration tests.
//!
//! This is `rumqttd` configured in code, which is how Vein will embed it too
//! (DEC-008, HUB-030). Each test gets its own broker on its own port so tests
//! stay independent and can run in parallel.
//!
//! Not `#[cfg(test)]`-gated because Cargo compiles each file in `tests/` as its
//! own crate; this one is included with `mod broker;`.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};

use rumqttd::{Broker, ConnectionSettings, RouterConfig, ServerSettings};

/// Asks the OS for a free port, then releases it. There is a race between this
/// and the broker binding, but the window is tiny and each test uses a distinct
/// port, which is enough for a test harness.
fn free_port() -> u16 {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind an ephemeral port");
    let port = listener
        .local_addr()
        .expect("read the bound address")
        .port();
    drop(listener);
    port
}

/// Starts a broker on a free port and returns that port. The broker runs on its
/// own thread for the rest of the test process.
pub async fn start() -> u16 {
    let port = free_port();
    let listen = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));

    let mut v4 = HashMap::new();
    v4.insert(
        "test".to_owned(),
        ServerSettings {
            name: "test".to_owned(),
            listen,
            tls: None,
            next_connection_delay_ms: 0,
            connections: ConnectionSettings {
                connection_timeout_ms: 10_000,
                max_payload_size: 64 * 1024,
                max_inflight_count: 200,
                auth: None,
                external_auth: None,
                dynamic_filters: true,
            },
        },
    );

    let config = rumqttd::Config {
        id: 0,
        router: RouterConfig {
            max_connections: 100,
            max_outgoing_packet_count: 200,
            max_segment_size: 104_857_600,
            max_segment_count: 10,
            custom_segment: None,
            initialized_filters: None,
            shared_subscriptions_strategy: Default::default(),
        },
        v4: Some(v4),
        v5: None,
        ws: None,
        cluster: None,
        console: None,
        bridge: None,
        prometheus: None,
        metrics: None,
    };

    std::thread::spawn(move || {
        let mut broker = Broker::new(config);
        // Runs until the process ends; a returned error is reported by the test
        // that then fails to connect.
        let _ = broker.start();
    });

    wait_until_listening(listen).await;
    port
}

/// Waits for the broker to accept connections, so tests do not race its startup.
async fn wait_until_listening(addr: SocketAddr) {
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(addr).await.is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the embedded broker never started listening on {addr}");
}
