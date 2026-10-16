//! The TLS the hub speaks to Canopy (P3-T08, HUB-050, SEC-002).
//!
//! HUB-050 is one sentence — MQTT over TLS 1.3 to Canopy's EMQX with the
//! hub's X.509 client certificate — and three separate claims, each of
//! which fails quietly if it is wrong. A hub that skips the client
//! certificate connects to a misconfigured broker and nobody notices
//! until an audit. A hub that trusts the public root store connects
//! happily to whoever holds a certificate for the broker's name. A hub
//! that negotiates TLS 1.2 is doing something DEC-027 was written to
//! avoid.
//!
//! So these run a real handshake — a `rustls` server against our client,
//! over `tokio::io::duplex`. No broker, no sockets, no certificates on
//! disk, and the thing being tested is the same `ClientConfig` the hub
//! uses.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use tendrix_pollen::tls::{self, TlsError};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio_rustls::{TlsAcceptor, TlsConnector};

const BROKER: &str = "canopy.example.test";

/// A certificate authority and what it signs, as PEM.
struct Ca {
    cert_pem: String,
    cert: rcgen::Certificate,
    key: rcgen::KeyPair,
}

impl Ca {
    fn new(name: &str) -> Self {
        let mut params = rcgen::CertificateParams::new(Vec::new()).expect("ca params");
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        let key = rcgen::KeyPair::generate().expect("ca key");
        let cert = params.self_signed(&key).expect("self-signed ca");
        Self {
            cert_pem: cert.pem(),
            cert,
            key,
        }
    }

    /// A leaf certificate and its key, as PEM.
    fn issue(&self, name: &str) -> (String, String) {
        let params = rcgen::CertificateParams::new(vec![name.to_owned()]).expect("leaf params");
        let leaf_key = rcgen::KeyPair::generate().expect("leaf key");
        let cert = params
            .signed_by(&leaf_key, &self.cert, &self.key)
            .expect("signed leaf");
        (cert.pem(), leaf_key.serialize_pem())
    }
}

fn der_of(pem: &str) -> Vec<u8> {
    tls::der_from_pem(pem)
        .expect("pem")
        .into_iter()
        .next()
        .expect("one block")
}

/// A `rustls` server standing in for EMQX's device listener: it demands
/// a client certificate from the device CA, exactly as P3-T04 set EMQX
/// up to do.
fn broker_config(server_ca: &Ca, device_ca: &Ca, demand_client_cert: bool) -> rustls::ServerConfig {
    let (cert_pem, key_pem) = server_ca.issue(BROKER);
    let certs = vec![CertificateDer::from(der_of(&cert_pem))];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(der_of(&key_pem)));

    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(der_of(&device_ca.cert_pem)))
        .expect("device ca");

    let builder = rustls::ServerConfig::builder();
    if demand_client_cert {
        let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots))
            .build()
            .expect("client verifier");
        builder.with_client_cert_verifier(verifier)
    } else {
        builder.with_no_client_auth()
    }
    .with_single_cert(certs, key)
    .expect("server config")
}

/// Runs one handshake and returns what the client made of it.
async fn handshake(
    client: rustls::ClientConfig,
    server: rustls::ServerConfig,
) -> Result<rustls::ProtocolVersion, String> {
    let (c, s) = tokio::io::duplex(16 * 1024);

    let server_side = tokio::spawn(async move {
        let acceptor = TlsAcceptor::from(Arc::new(server));
        match acceptor.accept(s).await {
            Ok(mut stream) => {
                let _ = stream.write_all(b"hello").await;
                let _ = stream.flush().await;
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    });

    let connector = TlsConnector::from(Arc::new(client));
    let name = ServerName::try_from(BROKER).expect("a name");
    let result = match connector.connect(name, c).await {
        Ok(mut stream) => {
            let mut buf = [0u8; 5];
            // Read, so a server that rejects the client certificate is
            // seen here too: with TLS 1.3 the client's handshake can
            // finish before the server has looked at its certificate.
            match stream.read_exact(&mut buf).await {
                Ok(_) => Ok(stream
                    .get_ref()
                    .1
                    .protocol_version()
                    .expect("a negotiated version")),
                Err(e) => Err(e.to_string()),
            }
        }
        Err(e) => Err(e.to_string()),
    };
    let _ = server_side.await;
    result
}

// --- HUB-050 -------------------------------------------------------------

#[tokio::test]
async fn a_device_certificate_connects_to_canopy() {
    let canopy = Ca::new("Canopy Root");
    let devices = Ca::new("Tendrix Device CA");
    let (cert, key) = devices.issue("hub-3f9a");

    let client = tls::client_config(&cert, &key, &canopy.cert_pem).expect("a client config");
    let version = handshake(client, broker_config(&canopy, &devices, true))
        .await
        .expect("the handshake should succeed");

    assert_eq!(
        version,
        rustls::ProtocolVersion::TLSv1_3,
        "HUB-050 says TLS 1.3"
    );
}

/// The pin. Canopy's broker is reached by name, and a name is not a
/// secret — anyone can obtain a publicly-trusted certificate for a
/// hostname they control. The hub trusts the one root it was given at
/// enrolment and nothing else.
#[tokio::test]
async fn a_broker_signed_by_another_authority_is_refused() {
    let canopy = Ca::new("Canopy Root");
    let impostor = Ca::new("Some Other Root");
    let devices = Ca::new("Tendrix Device CA");
    let (cert, key) = devices.issue("hub-3f9a");

    let client = tls::client_config(&cert, &key, &canopy.cert_pem).expect("a client config");
    let failure = handshake(client, broker_config(&impostor, &devices, true))
        .await
        .expect_err("a broker we do not trust must not be accepted");

    assert!(
        failure.contains("certificate")
            || failure.contains("Unknown")
            || failure.contains("issuer"),
        "refused for the right reason, not by accident: {failure}"
    );
}

/// The other half of mTLS. If the hub did not present its certificate
/// the connection would still work against a broker that does not ask —
/// which is how a misconfigured deployment stays unnoticed.
#[tokio::test]
async fn a_broker_that_demands_a_certificate_gets_one() {
    let canopy = Ca::new("Canopy Root");
    let devices = Ca::new("Tendrix Device CA");
    let strangers = Ca::new("Not The Device CA");

    // The control: our certificate works against this broker.
    let (ours, our_key) = devices.issue("hub-3f9a");
    let client = tls::client_config(&ours, &our_key, &canopy.cert_pem).expect("config");
    handshake(client, broker_config(&canopy, &devices, true))
        .await
        .expect("the device CA's certificate is accepted");

    // And one from an authority the broker does not know is not.
    let (theirs, their_key) = strangers.issue("hub-3f9a");
    let client = tls::client_config(&theirs, &their_key, &canopy.cert_pem).expect("config");
    handshake(client, broker_config(&canopy, &devices, true))
        .await
        .expect_err("a certificate from another authority must not get in");
}

// --- the PEM reader ------------------------------------------------------

#[test]
fn a_chain_of_two_certificates_is_read_as_two() {
    let ca = Ca::new("Canopy Root");
    let (leaf, _) = ca.issue("hub-3f9a");
    let chain = format!("{leaf}{}", ca.cert_pem);

    assert_eq!(tls::der_from_pem(&chain).expect("a chain").len(), 2);
}

#[test]
fn text_around_the_blocks_is_ignored() {
    let ca = Ca::new("Canopy Root");
    let annotated = format!("issued by Canopy, 2026\n{}trailing note\n", ca.cert_pem);

    assert_eq!(tls::der_from_pem(&annotated).expect("one block").len(), 1);
}

#[test]
fn nothing_that_is_not_pem_is_an_error_rather_than_an_empty_chain() {
    assert!(matches!(
        tls::der_from_pem("there is no certificate here"),
        Err(TlsError::NoPem)
    ));
}

#[test]
fn a_truncated_block_is_refused() {
    let ca = Ca::new("Canopy Root");
    let half = &ca.cert_pem[..ca.cert_pem.len() / 2];

    // The specific error, not merely "an error". Dropping the
    // unterminated check entirely also fails this input — with
    // `NoPem`, because the half block never closed and so never
    // produced one — so `is_err()` alone cannot tell the two apart.
    assert!(
        matches!(tls::der_from_pem(half), Err(TlsError::Unterminated)),
        "half a certificate is a truncated block, not an absent one"
    );

    // And a truncated block followed by a whole one must not be
    // silently reduced to the whole one.
    let (leaf, _) = ca.issue("hub-3f9a");
    let half_then_whole = format!("{half}\n{leaf}");
    assert!(
        matches!(
            tls::der_from_pem(&half_then_whole),
            Err(TlsError::Unterminated | TlsError::Base64 { .. })
        ),
        "a chain with a damaged block is not a chain"
    );
}

#[test]
fn a_block_whose_body_is_not_base64_is_refused() {
    let broken = "-----BEGIN CERTIFICATE-----\nnot base64 !!!\n-----END CERTIFICATE-----\n";
    assert!(matches!(
        tls::der_from_pem(broken),
        Err(TlsError::Base64 { .. })
    ));
}

#[test]
fn a_config_cannot_be_built_from_a_certificate_and_somebody_elses_key() {
    let ca = Ca::new("Canopy Root");
    let (cert, _) = ca.issue("hub-3f9a");
    let (_, other_key) = ca.issue("hub-other");

    assert!(
        tls::client_config(&cert, &other_key, &ca.cert_pem).is_err(),
        "a key that does not match the certificate is not a usable identity"
    );
}
