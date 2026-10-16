//! A real Mosquitto, configured exactly as Vein configures it, for the
//! enforcement tests.
//!
//! Two deliberate choices:
//!
//! * **MQTT 5 for the service listener.** Under 3.1.1 a denied publish is
//!   silently discarded and the publisher is told nothing, so a test could not
//!   tell "refused" from "delivered". MQTT 5 returns `PUBACK` reason code 135,
//!   *Not authorized*, which is the broker stating its decision.
//! * **`mosquitto_pub` for the device listener.** Driving mutual TLS from Rust
//!   would mean a TLS client crate, and the obvious one carries the
//!   `rustls-webpki` advisories in DEVELOPMENT.md finding 20. The CLI speaks TLS
//!   with client certificates natively and keeps that stack out of the tree.
//!
//! Certificates come from `openssl`, which avoids a Rust crypto dependency for
//! what is only a fixture. P3-T04 builds the real device CA.

#![allow(clippy::expect_used, clippy::panic, dead_code)]

use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tendrix_vein::acl::{Principal, Service};
use tendrix_vein::broker::{self, BrokerPaths, Credentials, Listeners};

/// What the broker decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    Refused,
}

/// Result of a load run.
///
/// `acknowledged`, not "published", and the distinction is the whole point:
/// `AsyncClient::publish().await` returns once the request is queued in the
/// client, not when the broker has taken responsibility for it. Only a
/// PUBACK is the broker's promise to deliver, so only acknowledged messages
/// may be counted as lost when they do not arrive (DEVELOPMENT.md finding 40).
#[derive(Debug, Clone, Copy)]
pub struct LoadReport {
    /// Messages handed to the client library. Not a promise of anything; kept
    /// so that a failure says *where* the gap is. `queued > acknowledged`
    /// means the client never got them to the broker; `acknowledged >
    /// received` means the broker took them and the subscriber did not see
    /// them, which is the only one that is Mosquitto's problem.
    pub queued: u64,
    /// Messages the broker returned a PUBACK for.
    pub acknowledged: u64,
    /// Messages the subscriber actually saw.
    pub received: u64,
    /// Acknowledged messages the subscriber never received.
    pub lost: u64,
    /// Clients that came back after being cut off mid-run.
    pub reconnects: u64,
    pub connect_failures: u64,
    pub elapsed: Duration,
}

#[derive(Debug)]
pub struct Broker {
    child: std::process::Child,
    /// Mosquitto's stderr, drained in the background. A fixture that says only
    /// "the broker never started" sends you looking in the wrong place; the
    /// broker almost always says exactly what it disliked.
    log: std::sync::Arc<std::sync::Mutex<String>>,
    listeners: Listeners,
    credentials: Credentials,
    dir: tempfile::TempDir,
    certs: Certs,
}

#[derive(Debug)]
struct Certs {
    ca: PathBuf,
    server_cert: PathBuf,
    server_key: PathBuf,
    dir: PathBuf,
}

/// Reserves `n` distinct free ports.
///
/// Every reservation is held until the last one is chosen. Binding and
/// releasing one at a time hands back the *same* port on the next call — the
/// kernel offers the port it just freed — so two listeners in one broker would
/// collide every time.
fn free_ports<const N: usize>() -> [u16; N] {
    let held: Vec<TcpListener> = (0..N)
        .map(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind ephemeral port"))
        .collect();
    let mut ports = [0_u16; N];
    for (slot, l) in ports.iter_mut().zip(&held) {
        *slot = l.local_addr().expect("local addr").port();
    }
    drop(held);
    ports
}

fn free_port() -> u16 {
    free_ports::<1>()[0]
}

/// Fails with an actionable message rather than skipping. A test that quietly
/// passes when its dependency is missing proves nothing, and this file backs the
/// SAF-001 traceability entry.
fn require(tool: &str) {
    let found = Command::new(tool)
        .arg("--help")
        .output()
        .or_else(|_| Command::new(tool).arg("-h").output())
        .is_ok();
    assert!(
        found,
        "`{tool}` is required by the Vein enforcement tests but was not found.\n\
         On Debian or Ubuntu:  sudo apt install mosquitto mosquitto-clients\n\
         These tests verify SAF-001 against a real broker and are not skipped."
    );
}

/// Returns a path to a Mosquitto that can read a config in a temp directory.
///
/// Debian and Ubuntu confine `/usr/sbin/mosquitto` with AppArmor, and the
/// profile allows only `/etc/mosquitto/**` and one file under
/// `/var/lib/mosquitto`. A broker started on the packaged path simply reports
/// "Unable to open config file" for anything a test writes.
///
/// AppArmor attaches profiles by executable path, so a copy at another path runs
/// unconfined. That needs no privileges and does not touch the system profile —
/// the alternative, editing `/etc/apparmor.d/local/mosquitto`, would require
/// root on every machine that runs the tests and would weaken a protection that
/// should stay in place for the real service.
fn unconfined_mosquitto(dir: &Path) -> PathBuf {
    let packaged = ["/usr/sbin/mosquitto", "/usr/bin/mosquitto"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.exists());
    let Some(packaged) = packaged else {
        // Not on a path we know: trust PATH and hope it is unconfined.
        return PathBuf::from("mosquitto");
    };
    let copy = dir.join("mosquitto");
    if std::fs::copy(&packaged, &copy).is_err() {
        return packaged;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&copy, std::fs::Permissions::from_mode(0o755));
    }
    copy
}

/// Starts the broker, retrying while the freshly written copy is still held
/// open for writing somewhere.
///
/// `ETXTBSY` here is not a mistake in the copy. These tests run in parallel,
/// and `Broker::start` both writes an executable and spawns processes
/// (`openssl` for the certificates). Between another thread's `fork` and its
/// `exec` the child holds a duplicate of every descriptor this process has
/// open — including, for that instant, the write handle to this copy. The
/// kernel then refuses to execute it. `O_CLOEXEC` does not help, because the
/// window is before the exec that would close it.
///
/// So it is transient by construction, and retrying is the fix rather than a
/// papering-over (DEVELOPMENT.md finding 41).
fn spawn_mosquitto(binary: &Path, conf: &Path) -> std::process::Child {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match Command::new(binary)
            .arg("-c")
            .arg(conf)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            Ok(child) => return child,
            Err(e)
                if e.raw_os_error() == Some(26) /* ETXTBSY */
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => panic!("start mosquitto ({}): {e}", binary.display()),
        }
    }
}

fn openssl(args: &[&str], cwd: &Path) {
    let out = Command::new("openssl")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run openssl");
    assert!(
        out.status.success(),
        "openssl {args:?} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A throwaway CA, a server certificate for `localhost`, and a client
/// certificate per device id. The common name is the device id, which is what
/// `use_identity_as_username` turns into the ACL's `%u`.
fn make_certs(dir: &Path, device_ids: &[&str]) -> Certs {
    std::fs::create_dir_all(dir).expect("certs dir");
    openssl(
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
            "-days",
            "1",
            "-subj",
            "/CN=tendrix-test-ca",
        ],
        dir,
    );
    openssl(
        &[
            "req",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "server.key",
            "-out",
            "server.csr",
            "-subj",
            "/CN=localhost",
        ],
        dir,
    );
    openssl(
        &[
            "x509",
            "-req",
            "-in",
            "server.csr",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-out",
            "server.pem",
            "-days",
            "1",
        ],
        dir,
    );
    for id in device_ids {
        openssl(
            &[
                "req",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                &format!("{id}.key"),
                "-out",
                &format!("{id}.csr"),
                "-subj",
                &format!("/CN={id}"),
            ],
            dir,
        );
        openssl(
            &[
                "x509",
                "-req",
                "-in",
                &format!("{id}.csr"),
                "-CA",
                "ca.pem",
                "-CAkey",
                "ca.key",
                "-CAcreateserial",
                "-out",
                &format!("{id}.pem"),
                "-days",
                "1",
            ],
            dir,
        );
    }
    Certs {
        ca: dir.join("ca.pem"),
        server_cert: dir.join("server.pem"),
        server_key: dir.join("server.key"),
        dir: dir.to_path_buf(),
    }
}

impl Broker {
    /// Starts a broker with Vein's generated configuration on free ports.
    pub async fn start(site_id: &str) -> Self {
        require("mosquitto");

        let dir = tempfile::tempdir().expect("tempdir");
        let etc = dir.path().join("etc");
        let var = dir.path().join("var");
        let certs = make_certs(&var.join("certs"), &["root-3f9a", "guard-01", "stem-7c21"]);

        // The generated config points at the canonical certificate paths, so the
        // fixture writes its throwaway certificates there.
        let mut paths = BrokerPaths::under(&etc, &var);
        paths.device_ca = certs.ca.clone();
        paths.server_cert = certs.server_cert.clone();
        paths.server_key = certs.server_key.clone();

        let [service_port, device_port] = free_ports::<2>();
        let listeners = Listeners {
            service_port,
            device_port,
            // A test must never listen on the network.
            device_bind: "127.0.0.1".to_owned(),
        };

        let credentials = Credentials::generate().expect("credentials");
        broker::write_all_with(site_id, &paths, &credentials, &listeners)
            .expect("write broker config");

        let binary = unconfined_mosquitto(dir.path());
        let mut child = spawn_mosquitto(&binary, &paths.conf_file);

        let log = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        if let Some(stderr) = child.stderr.take() {
            let sink = std::sync::Arc::clone(&log);
            std::thread::spawn(move || {
                use std::io::BufRead as _;
                for line in std::io::BufReader::new(stderr)
                    .lines()
                    .map_while(Result::ok)
                {
                    if let Ok(mut g) = sink.lock() {
                        g.push_str(&line);
                        g.push('\n');
                    }
                }
            });
        }

        let me = Self {
            child,
            log,
            listeners,
            credentials,
            dir,
            certs,
        };
        me.wait_until_listening().await;
        me
    }

    async fn wait_until_listening(&self) {
        let addr = (Ipv4Addr::LOCALHOST, self.listeners.service_port);
        for _ in 0..200 {
            if tokio::net::TcpStream::connect(addr).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!(
            "mosquitto never listened on {}. Its own output:\n{}\n--- config ---\n{}",
            self.listeners.service_port,
            self.log.lock().map(|g| g.clone()).unwrap_or_default(),
            std::fs::read_to_string(self.dir.path().join("etc/vein/mosquitto.conf"))
                .unwrap_or_else(|e| format!("(could not read config: {e})"))
        );
    }

    fn token(&self, service: Service) -> &str {
        self.credentials.token(service).expect("token")
    }

    fn v5_options(&self, client_id: &str, user: &str, pass: &str) -> rumqttc::v5::MqttOptions {
        let mut o =
            rumqttc::v5::MqttOptions::new(client_id, "127.0.0.1", self.listeners.service_port);
        o.set_credentials(user, pass);
        o.set_keep_alive(Duration::from_secs(5));
        o
    }

    /// Publishes as `service` to a topic no conformant client will encode,
    /// by writing the MQTT packets ourselves.
    ///
    /// HUB-055 names `dev/+/cmd`. MQTT 5 §3.3.2.1 forbids a wildcard in a
    /// PUBLISH topic, so `rumqttc` refuses to queue one and
    /// `mqtt-protocol-core`'s builder returns `MalformedPacket` — both
    /// correct, and both the wrong instrument for the question. What
    /// HUB-055 asks is what the *broker* does when a client sends one
    /// anyway, and a compromised Pollen is not using a library that
    /// checks.
    ///
    /// Hand-encoding carries its own trap: malformed bytes get the socket
    /// closed, which is indistinguishable from a refusal, so a broken
    /// encoder would read as a pass. `publishing_a_wildcard_is_refused`
    /// therefore sends the *same* encoder at a topic Pollen is allowed and
    /// requires it to succeed first.
    pub fn try_publish_raw(&self, service: Service, topic: &str) -> Outcome {
        use std::io::{Read as _, Write as _};

        /// MQTT's variable-length integer.
        fn varint(mut n: usize, out: &mut Vec<u8>) {
            loop {
                let mut byte = u8::try_from(n % 128).unwrap_or(0);
                n /= 128;
                if n > 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if n == 0 {
                    break;
                }
            }
        }

        /// A UTF-8 string, length-prefixed as MQTT writes them.
        fn mqtt_str(s: &str, out: &mut Vec<u8>) {
            let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(s.as_bytes());
        }

        fn frame(first_byte: u8, body: &[u8]) -> Vec<u8> {
            let mut packet = vec![first_byte];
            varint(body.len(), &mut packet);
            packet.extend_from_slice(body);
            packet
        }

        let user = service.username();
        let pass = self.token(service);

        // CONNECT, v5: clean start, username and password, no properties.
        let mut body = Vec::new();
        mqtt_str("MQTT", &mut body);
        body.push(5);
        body.push(0b1100_0010);
        body.extend_from_slice(&60u16.to_be_bytes());
        body.push(0);
        mqtt_str(&format!("raw-{user}-{}", free_port()), &mut body);
        mqtt_str(user, &mut body);
        let pass_len = u16::try_from(pass.len()).unwrap_or(u16::MAX);
        body.extend_from_slice(&pass_len.to_be_bytes());
        body.extend_from_slice(pass.as_bytes());
        let connect = frame(0x10, &body);

        // PUBLISH, QoS 1, packet id 1, no properties. The topic goes on
        // verbatim — that is the entire point of doing this by hand.
        let mut body = Vec::new();
        mqtt_str(topic, &mut body);
        body.extend_from_slice(&1u16.to_be_bytes());
        body.push(0);
        body.extend_from_slice(b"probe");
        let publish = frame(0x32, &body);

        let addr = std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, self.listeners.service_port));
        let Ok(mut sock) = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        else {
            return Outcome::Refused;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));

        if sock.write_all(&connect).is_err() {
            return Outcome::Refused;
        }
        let mut buf = [0u8; 64];
        match sock.read(&mut buf) {
            // CONNACK is 0x20; its reason code is the fourth byte.
            Ok(n) if n >= 4 && buf.first() == Some(&0x20) && buf.get(3) == Some(&0) => {}
            _ => panic!("the broker would not accept a hand-rolled CONNECT as {user}"),
        }

        if sock.write_all(&publish).is_err() {
            return Outcome::Refused;
        }
        let mut buf = [0u8; 64];
        match sock.read(&mut buf) {
            // PUBACK is 0x40. With a remaining length of 2 the reason is
            // absent and means success; otherwise it is the fourth byte.
            //
            // 0 is Success and 16 is NoMatchingSubscribers, which is the
            // usual answer here — the ACL let it through and nobody was
            // listening. Reading 16 as a refusal is what the control
            // caught on the first run. 135 is NotAuthorized, the one the
            // test is looking for.
            Ok(n) if n >= 4 && buf.first() == Some(&0x40) => match buf.get(1) {
                Some(2) => Outcome::Allowed,
                _ => match buf.get(4) {
                    Some(0 | 16) | None => Outcome::Allowed,
                    Some(_) => Outcome::Refused,
                },
            },
            // A DISCONNECT (0xE0), or the socket closed under us: the
            // broker rejected the packet outright.
            _ => Outcome::Refused,
        }
    }

    /// Publishes as `who` and reports whether the broker accepted it.
    ///
    /// Service principals go over the loopback listener with MQTT 5, so the
    /// verdict is the PUBACK reason code. Device principals go over TLS through
    /// `mosquitto_pub`.
    pub async fn try_publish(&self, who: &Principal, topic: &str) -> Outcome {
        match who {
            Principal::Service(s) => self.try_publish_as_service(*s, topic).await,
            Principal::Device(id) => self.try_publish_as_device(id, topic),
        }
    }

    async fn try_publish_as_service(&self, service: Service, topic: &str) -> Outcome {
        use rumqttc::v5::mqttbytes::v5::{Packet, PubAckReason};
        use rumqttc::v5::{AsyncClient, ConnectionError, Event, StateError};

        let opts = self.v5_options(
            &format!("test-{}-{}", service.username(), free_port()),
            service.username(),
            self.token(service),
        );
        let (client, mut loop_) = AsyncClient::new(opts, 16);
        client
            .publish(
                topic,
                rumqttc::v5::mqttbytes::QoS::AtLeastOnce,
                false,
                b"probe".to_vec(),
            )
            .await
            .expect("queue publish");

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(2), loop_.poll()).await {
                Ok(Ok(Event::Incoming(Packet::PubAck(ack)))) => {
                    return match ack.reason {
                        PubAckReason::Success | PubAckReason::NoMatchingSubscribers => {
                            Outcome::Allowed
                        }
                        // 135. The broker stating that the ACL refused it.
                        PubAckReason::NotAuthorized => Outcome::Refused,
                        other => panic!("unexpected PUBACK reason {other:?} for {topic}"),
                    };
                }
                Ok(Ok(Event::Incoming(Packet::Disconnect(d)))) => {
                    // Mosquitto may disconnect instead of acknowledging.
                    panic!("broker disconnected while publishing to {topic}: {d:?}");
                }
                Ok(Ok(_)) => {}
                // rumqttc's state machine treats a non-success PUBACK as a
                // connection error rather than handing over the packet, so the
                // broker's verdict arrives here instead of above.
                Ok(Err(ConnectionError::MqttState(StateError::PubAckFail {
                    reason: PubAckReason::NotAuthorized,
                }))) => return Outcome::Refused,
                Ok(Err(e)) => panic!("mqtt error publishing to {topic}: {e}"),
                Err(_) => {}
            }
        }
        panic!("no PUBACK for {topic} within 10s");
    }

    fn try_publish_as_device(&self, device_id: &str, topic: &str) -> Outcome {
        require("mosquitto_pub");
        let out = Command::new("mosquitto_pub")
            .args([
                "-h",
                "127.0.0.1",
                "-p",
                &self.listeners.device_port.to_string(),
                "-V",
                "5",
                "--cafile",
                &self.certs.ca.display().to_string(),
                "--cert",
                &self
                    .certs
                    .dir
                    .join(format!("{device_id}.pem"))
                    .display()
                    .to_string(),
                "--key",
                &self
                    .certs
                    .dir
                    .join(format!("{device_id}.key"))
                    .display()
                    .to_string(),
                "--insecure", // the fixture's server CN is `localhost`, not a real host
                "-i",
                device_id,
                "-q",
                "1",
                "-t",
                topic,
                "-m",
                "probe",
                "-d",
            ])
            .output()
            .expect("run mosquitto_pub");
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if log.contains("Not authorized") || log.contains("not authorised") {
            return Outcome::Refused;
        }
        if out.status.success() && log.contains("PUBACK") {
            return Outcome::Allowed;
        }
        panic!("mosquitto_pub gave no clear verdict for {topic}:\n{log}");
    }

    /// Connects with no credentials at all (PRO-033).
    pub async fn try_connect_anonymous(&self) -> Outcome {
        self.connect_outcome(None).await
    }

    /// Connects with a username and password of the caller's choosing.
    pub async fn try_connect_with(&self, user: &str, pass: &str) -> Outcome {
        self.connect_outcome(Some((user.to_owned(), pass.to_owned())))
            .await
    }

    async fn connect_outcome(&self, creds: Option<(String, String)>) -> Outcome {
        use rumqttc::v5::mqttbytes::v5::{ConnectReturnCode, Packet};
        use rumqttc::v5::{AsyncClient, Event, MqttOptions};

        let mut o = MqttOptions::new(
            format!("test-anon-{}", free_port()),
            "127.0.0.1",
            self.listeners.service_port,
        );
        if let Some((u, p)) = creds {
            o.set_credentials(u, p);
        }
        o.set_keep_alive(Duration::from_secs(5));
        let (_client, mut loop_) = AsyncClient::new(o, 8);

        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(2), loop_.poll()).await {
                Ok(Ok(Event::Incoming(Packet::ConnAck(ack)))) => {
                    return if ack.code == ConnectReturnCode::Success {
                        Outcome::Allowed
                    } else {
                        Outcome::Refused
                    };
                }
                // A refused connection often surfaces as the transport closing.
                Ok(Err(_)) => return Outcome::Refused,
                Ok(Ok(_)) => {}
                Err(_) => {}
            }
        }
        panic!("no CONNACK within 10s");
    }

    /// HUB-032's reconnect storm: a fleet connects, publishes QoS 1 traffic,
    /// is cut off **all at once** mid-run, reconnects, and carries on. Nothing
    /// the broker acknowledged may fail to reach the subscriber.
    ///
    /// Three things here are load-bearing, and each was a bug first
    /// (DEVELOPMENT.md finding 40):
    ///
    /// * The subscription is **confirmed** before anything publishes.
    /// * Only **acknowledged** messages are counted, and the client waits for
    ///   its acknowledgements before being dropped.
    /// * The clients really are disconnected and reconnected, which is what
    ///   the requirement is about and what the earlier version only claimed.
    pub async fn load_test(
        &self,
        clients: usize,
        per_second: u64,
        duration: Duration,
    ) -> LoadReport {
        use rumqttc::v5::mqttbytes::v5::Packet;
        use rumqttc::v5::{AsyncClient, Event};
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::Arc;

        let started = Instant::now();
        let acl = tendrix_vein::Acl::for_site("home-1").expect("acl");
        let t = acl.topics();
        // Rings reads telemetry, so it is the legitimate observer here.
        let reader_topic = t.any_device_telemetry();

        let ropts = self.v5_options("load-reader", "rings", self.token(Service::Rings));
        let (reader, mut rloop) = AsyncClient::new(ropts, 4096);
        reader
            .subscribe(&reader_topic, rumqttc::v5::mqttbytes::QoS::AtLeastOnce)
            .await
            .expect("subscribe");
        // `subscribe().await` only queues the request — the packet has not
        // reached the socket, let alone the broker. Publishing on that promise
        // means the first messages arrive before the subscription exists and
        // are correctly not delivered: a loss the harness invents and then
        // reports as the broker's (finding 19, and finding 40 for this one).
        await_suback(&mut rloop).await;

        let received = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&received);
        let reader_pump = tokio::spawn(async move {
            while let Ok(event) = rloop.poll().await {
                if let Event::Incoming(Packet::Publish(_)) = event {
                    seen.fetch_add(1, Ordering::Relaxed);
                }
            }
        });

        // One round per second. The fleet is cut off halfway through.
        let rounds = duration.as_secs().max(2);
        let cut_at = (rounds / 2).max(1);
        let per_client = (per_second / clients.max(1) as u64).max(1);

        let mut handles = Vec::new();
        for n in 0..clients {
            // The radio service is allowed to publish device telemetry
            // (FW-071), and the same client id each time, so the reconnect is
            // a reconnect rather than a new client.
            let opts = self.v5_options(&format!("load-{n}"), "radio", self.token(Service::Radio));
            let topic = t.device_telemetry(&format!("root-{n:04}"));
            handles.push(tokio::spawn(async move {
                let before = publish_rounds(opts.clone(), &topic, per_client, cut_at).await;
                // The client was dropped at the end of that call: this is the
                // storm. Everyone reconnects at roughly the same moment.
                let after = publish_rounds(opts, &topic, per_client, rounds - cut_at).await;
                (
                    before.queued + after.queued,
                    before.acked + after.acked,
                    after.acked > 0,
                )
            }));
        }

        let mut queued = 0_u64;
        let mut acknowledged = 0_u64;
        let mut reconnects = 0_u64;
        let mut connect_failures = 0_u64;
        for h in handles {
            match h.await {
                Ok((q, acked, came_back)) => {
                    queued += q;
                    acknowledged += acked;
                    if came_back {
                        reconnects += 1;
                    } else {
                        connect_failures += 1;
                    }
                }
                Err(_) => connect_failures += 1,
            }
        }

        // Wait for the subscriber to go quiet rather than for a fixed time: a
        // loaded machine takes longer, and a fixed sleep turns that into a
        // phantom loss.
        let mut last = received.load(Ordering::Relaxed);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let now = received.load(Ordering::Relaxed);
            if now == last && now >= acknowledged {
                break;
            }
            if now == last && Instant::now() > deadline {
                break;
            }
            last = now;
        }
        reader_pump.abort();

        let got = received.load(Ordering::Relaxed);
        LoadReport {
            queued,
            acknowledged,
            received: got,
            lost: acknowledged.saturating_sub(got),
            reconnects,
            connect_failures,
            elapsed: started.elapsed(),
        }
    }
}

/// Drives an event loop until the broker confirms the subscription.
async fn await_suback(loop_: &mut rumqttc::v5::EventLoop) {
    use rumqttc::v5::mqttbytes::v5::Packet;
    use rumqttc::v5::Event;

    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), loop_.poll()).await {
            Ok(Ok(Event::Incoming(Packet::SubAck(_)))) => return,
            Ok(Ok(_)) => {}
            Ok(Err(e)) => panic!("the subscriber's connection failed: {e}"),
            Err(_) => {}
        }
    }
    panic!("no SUBACK within 15 s");
}

/// What one segment of one client's run achieved.
#[derive(Debug, Clone, Copy)]
struct Segment {
    queued: u64,
    acked: u64,
}

/// Publishes `per_round` messages a second for `rounds` seconds and returns
/// how many were queued and how many the broker **acknowledged**.
///
/// The wait at the end is not politeness. `publish().await` hands the message
/// to the client's request queue and returns; dropping the client discards
/// whatever is still in that queue. Counting those as published — as the first
/// version of this harness did — invents a loss at the end of every run.
async fn publish_rounds(
    opts: rumqttc::v5::MqttOptions,
    topic: &str,
    per_round: u64,
    rounds: u64,
) -> Segment {
    use rumqttc::v5::mqttbytes::v5::Packet;
    use rumqttc::v5::{AsyncClient, Event};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    let (client, mut l) = AsyncClient::new(opts, 256);
    let acked = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&acked);
    let pump = tokio::spawn(async move {
        while let Ok(event) = l.poll().await {
            if let Event::Incoming(Packet::PubAck(_)) = event {
                counter.fetch_add(1, Ordering::Relaxed);
            }
        }
    });

    let mut queued = 0_u64;
    for _ in 0..rounds {
        for _ in 0..per_round {
            if client
                .publish(
                    topic,
                    rumqttc::v5::mqttbytes::QoS::AtLeastOnce,
                    false,
                    b"t".to_vec(),
                )
                .await
                .is_ok()
            {
                queued += 1;
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    let deadline = Instant::now() + Duration::from_secs(20);
    while acked.load(Ordering::Relaxed) < queued && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let total = acked.load(Ordering::Relaxed);
    drop(client);
    pump.abort();
    Segment {
        queued,
        acked: total,
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // `dir` is dropped after, removing the certificates and config.
        let _ = &self.dir;
    }
}
