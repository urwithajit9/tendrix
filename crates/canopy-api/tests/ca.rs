//! The Tendrix device CA (P3-T04, CLD-002, CLD-003).
//!
//! What a certificate authority has to get right is mostly what it refuses.
//! A CA that signs whatever subject the requester asked for is not an
//! authority over anything — the device chooses its key, Canopy chooses its
//! name — and a leaf that can itself sign is a device that can mint its
//! neighbours' identities.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use tendrix_canopy_api::ca::{Ca, CaError, CaMaterial, SiteCa, LEAF_LIFETIME_DAYS};
use time::OffsetDateTime;
use uuid::Uuid;

fn ca() -> Ca {
    let material = CaMaterial::generate("canopy.test").expect("generate");
    Ca::load(
        &material.intermediate_cert_pem,
        &material.intermediate_key_pem,
        &material.root_cert_pem,
    )
    .expect("load")
}

/// A device's CSR, as the firmware would make one.
fn csr(common_name: &str) -> String {
    use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair};
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, common_name);
    params.distinguished_name = dn;
    let key = KeyPair::generate().expect("key");
    params
        .serialize_request(&key)
        .expect("csr")
        .pem()
        .expect("pem")
}

#[test]
fn generating_a_ca_produces_a_root_that_signed_an_intermediate() {
    let material = CaMaterial::generate("canopy.test").expect("generate");
    for pem in [
        &material.root_cert_pem,
        &material.intermediate_cert_pem,
        &material.root_key_pem,
        &material.intermediate_key_pem,
    ] {
        assert!(pem.contains("-----BEGIN"), "not PEM: {pem}");
    }
    assert!(
        Ca::load(
            &material.intermediate_cert_pem,
            &material.intermediate_key_pem,
            &material.root_cert_pem,
        )
        .is_ok(),
        "the intermediate it just made does not load"
    );
}

/// The chain a device is given must be the intermediate, not the root. A
/// device that trusts the root directly has no way to be told the
/// intermediate was rotated.
#[test]
fn an_issued_certificate_comes_with_the_intermediate() {
    let ca = ca();
    let device = Uuid::new_v4();
    let site = Uuid::new_v4();
    let issued = ca
        .issue(
            &csr("whatever the device asked for"),
            device,
            site,
            OffsetDateTime::now_utc(),
        )
        .expect("issue");

    assert!(issued
        .certificate_pem
        .contains("-----BEGIN CERTIFICATE-----"));
    assert_eq!(
        issued
            .chain_pem
            .matches("-----BEGIN CERTIFICATE-----")
            .count(),
        1,
        "the chain should be the intermediate alone"
    );
    assert_ne!(issued.chain_pem, issued.certificate_pem);
}

/// The device picks its key; **Canopy** picks its name. Honouring the
/// subject in the CSR would let a device enrol as another device, which is
/// the whole of the authorisation model gone.
///
/// Read out of the signed certificate, not out of the `Issued` struct. The
/// first version of this test compared the bookkeeping strings Canopy fills
/// in beside the certificate, and passed happily against an `issue` that
/// copied the requested subject straight through — the fields it checked
/// were not the ones that end up on the wire.
#[test]
fn the_subject_is_canopys_choice_and_not_the_requesters() {
    let ca = ca();
    let device = Uuid::new_v4();
    let site = Uuid::new_v4();
    let issued = ca
        .issue(&csr("admin"), device, site, OffsetDateTime::now_utc())
        .expect("issue");

    let der = pem_body(&issued.certificate_pem);
    let (_, cert) = x509_parser::parse_x509_certificate(&der).expect("parse");
    let subject = cert.subject().to_string();

    assert!(
        subject.contains(&device.to_string()),
        "the certificate is not in the device's name: {subject}"
    );
    assert!(
        !subject.to_lowercase().contains("admin"),
        "the requested subject survived into the certificate: {subject}"
    );
    assert!(
        subject.contains(&site.to_string()),
        "the certificate does not record its site: {subject}"
    );
    // And the struct beside it agrees with the certificate, since the rest
    // of Canopy reads the struct.
    assert_eq!(issued.common_name, device.to_string());
}

#[test]
fn the_fingerprint_identifies_the_certificate() {
    let ca = ca();
    let now = OffsetDateTime::now_utc();
    let a = ca
        .issue(&csr("a"), Uuid::new_v4(), Uuid::new_v4(), now)
        .expect("a");
    let b = ca
        .issue(&csr("b"), Uuid::new_v4(), Uuid::new_v4(), now)
        .expect("b");

    assert_eq!(a.fingerprint.len(), 64, "a SHA-256 in hex is 64 characters");
    assert_ne!(a.fingerprint, b.fingerprint);
    assert!(a.fingerprint.chars().all(|c| c.is_ascii_hexdigit()));
}

/// Proof of possession. A CSR is only evidence that the requester holds the
/// private key because it is signed by it; one that is not, or has been
/// edited, must be refused rather than signed.
#[test]
fn a_csr_that_is_not_properly_signed_is_refused() {
    let ca = ca();
    let now = OffsetDateTime::now_utc();

    for rubbish in [
        "",
        "not a csr",
        "-----BEGIN CERTIFICATE REQUEST-----\nbm90IGEgY3Ny\n-----END CERTIFICATE REQUEST-----\n",
    ] {
        assert!(
            matches!(
                ca.issue(rubbish, Uuid::new_v4(), Uuid::new_v4(), now),
                Err(CaError::Csr(_))
            ),
            "`{rubbish}` was signed"
        );
    }

    // A real CSR with its last signature byte flipped: the body still parses,
    // and only checking the signature catches it.
    let good = csr("tamper");
    let der = pem_body(&good);
    let mut der = der;
    let last = der.len() - 1;
    der[last] ^= 0x01;
    let tampered = to_pem("CERTIFICATE REQUEST", &der);
    assert!(
        ca.issue(&tampered, Uuid::new_v4(), Uuid::new_v4(), now)
            .is_err(),
        "a CSR whose signature does not match its contents was signed"
    );
}

/// A leaf that can sign is a device that can issue its neighbours'
/// identities. This is the single most important property of the whole file.
#[test]
fn a_device_certificate_cannot_sign_anything() {
    let ca = ca();
    let issued = ca
        .issue(
            &csr("leaf"),
            Uuid::new_v4(),
            Uuid::new_v4(),
            OffsetDateTime::now_utc(),
        )
        .expect("issue");

    let der = pem_body(&issued.certificate_pem);
    let (_, cert) = x509_parser::parse_x509_certificate(&der).expect("parse");

    let basic = cert
        .basic_constraints()
        .expect("basic constraints parse")
        .expect("a leaf must carry basic constraints");
    assert!(
        !basic.value.ca,
        "the device certificate is a CA certificate"
    );

    let usage = cert.key_usage().expect("parse").expect("key usage");
    assert!(
        !usage.value.key_cert_sign(),
        "the device may sign certificates"
    );
    assert!(
        usage.value.digital_signature(),
        "the device cannot authenticate"
    );
}

/// The basic constraints a certificate actually carries: (is a CA, path
/// length).
fn constraints(pem: &str) -> (bool, Option<u32>) {
    let der = pem_body(pem);
    let (_, cert) = x509_parser::parse_x509_certificate(&der).expect("parse");
    let basic = cert
        .basic_constraints()
        .expect("parse")
        .expect("an authority must carry basic constraints");
    (basic.value.ca, basic.value.path_len_constraint)
}

/// The platform intermediate must be a CA that can delegate exactly once —
/// to a site's own authority (P6-T09) — and no further.
///
/// This was `Some(0)` before P6-T09: the intermediate signed devices
/// directly. The property it protected — that nothing a device's issuer
/// signs can itself sign — now belongs to the site authority, and the next
/// test holds it there.
#[test]
fn the_intermediate_is_a_constrained_authority() {
    let material = CaMaterial::generate("canopy.test").expect("generate");
    assert_eq!(
        constraints(&material.intermediate_cert_pem),
        (true, Some(1)),
        "the intermediate may delegate further than one site authority"
    );
}

/// A site's authority signs that site's devices and nothing that can sign
/// in turn.
#[test]
fn a_site_authority_cannot_delegate() {
    let site = ca()
        .site_authority(Uuid::new_v4(), OffsetDateTime::now_utc())
        .expect("a site authority");
    assert_eq!(
        constraints(&site.cert_pem),
        (true, Some(0)),
        "a site authority may delegate to a further CA"
    );
}

/// P6-T09: one intermediate signed every device Canopy ever enrolled. Each
/// site now has its own, so one site's issuing key is not every site's.
#[test]
fn every_site_gets_an_authority_of_its_own() {
    let ca = ca();
    let now = OffsetDateTime::now_utc();
    let a = ca.site_authority(Uuid::new_v4(), now).expect("a");
    let b = ca.site_authority(Uuid::new_v4(), now).expect("b");
    assert_ne!(a.cert_pem, b.cert_pem);
    assert_ne!(a.key_pem, b.key_pem);
}

/// A device issued under its site's authority presents a chain that leads
/// to the root its hub pins — site authority, then the intermediate. Checked
/// by a real path validator rather than by comparing names.
#[test]
fn a_device_under_a_site_authority_chains_to_the_root() {
    use rustls::pki_types::{CertificateDer, UnixTime};
    use std::sync::Arc;

    let material = CaMaterial::generate("canopy.test").expect("generate");
    let ca = Ca::load(
        &material.intermediate_cert_pem,
        &material.intermediate_key_pem,
        &material.root_cert_pem,
    )
    .expect("load");
    let now = OffsetDateTime::now_utc();
    let site = Uuid::new_v4();
    let authority = ca.site_authority(site, now).expect("site authority");
    let site_ca = SiteCa::load(&authority.cert_pem, &authority.key_pem, &ca).expect("load site");
    let issued = site_ca
        .issue(&csr("leaf"), Uuid::new_v4(), site, now)
        .expect("issue");

    assert_eq!(
        issued
            .chain_pem
            .matches("-----BEGIN CERTIFICATE-----")
            .count(),
        2,
        "the chain should be the site authority, then the intermediate"
    );

    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(pem_body(&material.root_cert_pem)))
        .expect("root");
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier =
        rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
            .build()
            .expect("verifier");

    let leaf = CertificateDer::from(pem_body(&issued.certificate_pem));
    let chain: Vec<CertificateDer<'static>> = issued
        .chain_pem
        .split_inclusive("-----END CERTIFICATE-----")
        .filter(|p| p.contains("BEGIN"))
        .map(|p| CertificateDer::from(pem_body(p)))
        .collect();
    verifier
        .verify_client_cert(&leaf, &chain, UnixTime::now())
        .expect("the device's chain does not lead to the root");

    // And without the site authority in the chain, it does not: the
    // intermediate alone is not the device's issuer.
    assert!(verifier
        .verify_client_cert(&leaf, &chain[1..], UnixTime::now())
        .is_err());
}

/// The chain a device presents is written straight after its leaf into one
/// file, and OpenSSL — mosquitto, and EMQX's own reading of it — refuses a
/// PEM whose `END` line runs into the next `BEGIN`. That is how the first
/// version failed `make canopy-check`: the site authority read back from
/// `ca.pem` lost its trailing newline, and every device under it got a
/// chain no TLS client could load. Checked through the stored path, as
/// enrolment uses it.
#[test]
fn a_stored_site_authoritys_chain_is_well_formed_pem() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ca = ca();
    let site = Uuid::new_v4();
    let now = OffsetDateTime::now_utc();
    // Twice: the first call makes `ca.pem`, the second reads it back.
    for _ in 0..2 {
        let site_ca = tendrix_canopy_api::castore::site_ca(dir.path(), &ca, site, now)
            .expect("site authority")
            .expect("this intermediate can delegate");
        let issued = site_ca
            .issue(&csr("leaf"), Uuid::new_v4(), site, now)
            .expect("issue");
        let file = format!("{}{}", issued.certificate_pem, issued.chain_pem);
        for line in file.lines() {
            assert!(
                matches!(
                    line,
                    "-----BEGIN CERTIFICATE-----" | "-----END CERTIFICATE-----"
                ) || !line.starts_with("-----"),
                "a PEM boundary runs into another: {line:?}"
            );
        }
        assert_eq!(file.matches("-----BEGIN CERTIFICATE-----").count(), 3);
    }
}

/// Migration: an authority made before P6-T09 has an intermediate with path
/// length 0, which cannot sign a site authority — a validator would reject
/// every device under one. Canopy must say so rather than mint them, and
/// keep issuing from the intermediate as it always did.
#[test]
fn an_intermediate_from_before_site_authorities_cannot_make_one() {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair};
    let root_key = KeyPair::generate().expect("key");
    let mut root = CertificateParams::default();
    root.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
    let root = root.self_signed(&root_key).expect("root");
    let inter_key = KeyPair::generate().expect("key");
    let mut inter = CertificateParams::default();
    inter.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    let inter = inter
        .signed_by(&inter_key, &root, &root_key)
        .expect("intermediate");

    let legacy = Ca::load(&inter.pem(), &inter_key.serialize_pem(), &root.pem()).expect("load");
    assert!(!legacy.can_delegate());
    assert!(legacy
        .site_authority(Uuid::new_v4(), OffsetDateTime::now_utc())
        .is_err());
    // It still enrols devices the way it always did.
    assert!(legacy
        .issue(
            &csr("legacy"),
            Uuid::new_v4(),
            Uuid::new_v4(),
            OffsetDateTime::now_utc()
        )
        .is_ok());
}

#[test]
fn a_device_certificate_expires() {
    let ca = ca();
    let now = OffsetDateTime::now_utc();
    let issued = ca
        .issue(&csr("expiring"), Uuid::new_v4(), Uuid::new_v4(), now)
        .expect("issue");

    let expected = now + time::Duration::days(LEAF_LIFETIME_DAYS);
    let difference = issued.not_after - expected;
    assert!(
        difference.abs() < time::Duration::minutes(1),
        "not_after is {} rather than {expected}",
        issued.not_after
    );
}

/// The command-signing key (CLD-003) is **not** the CA. A hub pins it at
/// enrolment, so rotating a TLS intermediate must not invalidate every
/// hub's trust in Canopy's commands, and vice versa.
#[test]
fn the_command_signing_key_is_separate_from_the_ca() {
    let material = CaMaterial::generate("canopy.test").expect("generate");
    assert!(!material.command_key_hex.is_empty());
    assert_eq!(material.command_key_hex.len(), 64);
    assert!(!material
        .intermediate_key_pem
        .contains(&material.command_key_hex));
    assert!(!material.root_key_pem.contains(&material.command_key_hex));
}

// --- helpers --------------------------------------------------------------

fn pem_body(pem: &str) -> Vec<u8> {
    use base64::Engine as _;
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .expect("base64")
}

fn to_pem(label: &str, der: &[u8]) -> String {
    use base64::Engine as _;
    let body = base64::engine::general_purpose::STANDARD.encode(der);
    let wrapped: Vec<String> = body
        .as_bytes()
        .chunks(64)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        wrapped.join("\n")
    )
}

/// What the CA directory looks like on disk (CLD-002).
///
/// The division is the point: EMQX mounts this directory and runs as
/// another user, so what it can read has to be exactly the public chain and
/// its own server key — never the key that signs certificates, and never
/// the one that signs commands.
#[test]
fn the_signing_keys_are_not_readable_by_the_broker() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().expect("tempdir");
    tendrix_canopy_api::castore::init(
        dir.path(),
        "canopy.test",
        &["localhost".to_owned()],
        ("tendrix-downlink", "a-secret"),
    )
    .expect("init");

    for (name, mode) in [
        ("root.key", 0o600),
        ("intermediate.key", 0o600),
        ("command.key", 0o600),
    ] {
        let got = std::fs::metadata(dir.path().join(name))
            .expect(name)
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(got, mode, "{name} is {got:o}, so another user can read it");
    }

    for name in ["chain.pem", "emqx.crt", "emqx.key", "root.crt"] {
        let got = std::fs::metadata(dir.path().join(name))
            .expect(name)
            .permissions()
            .mode()
            & 0o004;
        assert_eq!(
            got, 0o004,
            "EMQX runs as another user and cannot read {name}"
        );
    }
}

/// Replacing an authority invalidates every device in the field, so it has
/// to be a deliberate act and not something a restart can do.
#[test]
fn ca_init_refuses_to_overwrite_an_authority() {
    let dir = tempfile::tempdir().expect("tempdir");
    let hosts = ["localhost".to_owned()];
    let api = ("tendrix-downlink", "a-secret");
    tendrix_canopy_api::castore::init(dir.path(), "canopy.test", &hosts, api).expect("first");

    let again = tendrix_canopy_api::castore::init(dir.path(), "canopy.test", &hosts, api);
    assert!(again.is_err(), "a second ca-init replaced the authority");
}
