//! The Tendrix device CA (CLD-002) and Canopy's command-signing key (CLD-003).
//!
//! Two levels. The **root** signs one thing, the intermediate, and then has
//! no further job: its private key is meant to leave the machine, so that
//! compromising a running Canopy costs an intermediate rather than the
//! trust anchor every device in the field has burned into it. The
//! **intermediate** is what `canopy-api` holds and what signs devices.
//!
//! The honest caveat, written here because it is the kind of thing that
//! quietly does not happen: `generate` writes the root key to disk, because
//! a program cannot take a key offline for you. Whether the root is really
//! offline depends on an operator moving `root.key` and deleting it, and
//! `ca-init` says so loudly. Canopy never reads that file again — it loads
//! only the intermediate — so an operator who does remove it loses nothing
//! until the day the intermediate is rotated.
//!
//! Three rules the issuing path follows:
//!
//! * **The device chooses its key; Canopy chooses its name.** The CSR is
//!   read for its public key and its self-signature, and its subject is
//!   discarded. A CA that signs the subject it was asked for is not an
//!   authority over anything.
//! * **A leaf cannot sign.** `basicConstraints: CA:FALSE` and no
//!   `keyCertSign`, or a device could mint its neighbours' identities.
//! * **The site is in the subject.** EMQX's authorisation asks Canopy
//!   rather than reading the certificate (`routes::emqx`), but a
//!   certificate that does not say which garden it belongs to would make a
//!   file-based ACL impossible to fall back to, and makes a packet capture
//!   unreadable to an operator.

use rcgen::{
    BasicConstraints, Certificate, CertificateParams, CertificateSigningRequestParams,
    CertifiedKey, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose, SanType,
};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;

/// How long a device certificate lasts. A year: long enough that renewal is
/// not a weekly event, short enough that a device nobody has touched in
/// longer has to come back and prove it still belongs.
pub const LEAF_LIFETIME_DAYS: i64 = 365;
const INTERMEDIATE_LIFETIME_DAYS: i64 = 365 * 5;
const ROOT_LIFETIME_DAYS: i64 = 365 * 20;

#[derive(Debug, thiserror::Error)]
pub enum CaError {
    #[error("the certificate signing request is not usable: {0}")]
    Csr(String),
    #[error("the certificate authority could not be loaded: {0}")]
    Load(String),
    #[error("the certificate could not be issued: {0}")]
    Issue(String),
}

/// Everything `ca-init` produces, in memory. The caller writes it out and
/// decides what to keep.
#[derive(Debug, Clone)]
pub struct CaMaterial {
    pub root_cert_pem: String,
    /// **Take this off the machine.** Canopy never reads it again.
    pub root_key_pem: String,
    pub intermediate_cert_pem: String,
    pub intermediate_key_pem: String,
    /// CLD-003's Ed25519 command-signing key, as 64 hexadecimal characters.
    /// Deliberately not the CA: hubs pin the public half at enrolment, so
    /// rotating a TLS intermediate must not invalidate every hub's trust in
    /// Canopy's commands.
    pub command_key_hex: String,
}

impl CaMaterial {
    /// Make a new authority. `name` goes into the subjects so an operator
    /// looking at a certificate can tell whose it is.
    ///
    /// # Errors
    /// If key generation or signing fails.
    pub fn generate(name: &str) -> Result<Self, CaError> {
        let now = OffsetDateTime::now_utc();

        let mut root_params = CertificateParams::default();
        root_params.distinguished_name = dn(&format!("Tendrix Device Root CA ({name})"), None);
        // Constrained(2): root, intermediate, site authority, device
        // (P6-T09). It was 1 before per-site authorities.
        root_params.is_ca = IsCa::Ca(BasicConstraints::Constrained(2));
        root_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        root_params.not_before = now;
        root_params.not_after = now + time::Duration::days(ROOT_LIFETIME_DAYS);

        let root_key = KeyPair::generate().map_err(|e| CaError::Issue(e.to_string()))?;
        let root = root_params
            .self_signed(&root_key)
            .map_err(|e| CaError::Issue(e.to_string()))?;

        let mut inter_params = CertificateParams::default();
        inter_params.distinguished_name = dn(&format!("Tendrix Device Issuing CA ({name})"), None);
        // Constrained(1): the intermediate signs one authority per site
        // (P6-T09), and those sign devices and nothing that can sign in
        // turn. An intermediate from before P6-T09 is Constrained(0) and
        // keeps signing devices directly; see `Ca::can_delegate`.
        inter_params.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
        inter_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        inter_params.not_before = now;
        inter_params.not_after = now + time::Duration::days(INTERMEDIATE_LIFETIME_DAYS);

        let inter_key = KeyPair::generate().map_err(|e| CaError::Issue(e.to_string()))?;
        let intermediate = inter_params
            .signed_by(&inter_key, &root, &root_key)
            .map_err(|e| CaError::Issue(e.to_string()))?;

        let mut command_seed = [0_u8; 32];
        {
            use rand::RngCore as _;
            rand::thread_rng().fill_bytes(&mut command_seed);
        }

        Ok(Self {
            root_cert_pem: root.pem(),
            root_key_pem: root_key.serialize_pem(),
            intermediate_cert_pem: intermediate.pem(),
            intermediate_key_pem: inter_key.serialize_pem(),
            command_key_hex: command_seed.iter().map(|b| format!("{b:02x}")).collect(),
        })
    }

    /// A server certificate for EMQX, signed by this authority, for the
    /// names devices will connect to.
    ///
    /// # Errors
    /// If signing fails.
    pub fn server_certificate(&self, hosts: &[String]) -> Result<CertifiedKey, CaError> {
        let ca = Ca::load(
            &self.intermediate_cert_pem,
            &self.intermediate_key_pem,
            &self.root_cert_pem,
        )?;
        let now = OffsetDateTime::now_utc();

        let mut params = CertificateParams::default();
        params.distinguished_name = dn("Tendrix Canopy MQTT", None);
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.not_before = now;
        params.not_after = now + time::Duration::days(INTERMEDIATE_LIFETIME_DAYS);
        // A host that is not a usable DNS name or address is dropped rather
        // than guessed at: a server certificate with a made-up name in it
        // fails at handshake time on a device in a garden, which is the
        // worst place to discover a typo in an environment variable.
        params.subject_alt_names = hosts
            .iter()
            .filter_map(|h| match h.parse::<std::net::IpAddr>() {
                Ok(ip) => Some(SanType::IpAddress(ip)),
                Err(_) => h.clone().try_into().ok().map(SanType::DnsName),
            })
            .collect();
        if params.subject_alt_names.is_empty() {
            return Err(CaError::Issue(format!(
                "none of {hosts:?} is a DNS name or an IP address, so the \
                 server certificate would match nothing"
            )));
        }

        let key = KeyPair::generate().map_err(|e| CaError::Issue(e.to_string()))?;
        let cert = params
            .signed_by(&key, &ca.intermediate, &ca.intermediate_key)
            .map_err(|e| CaError::Issue(e.to_string()))?;
        Ok(CertifiedKey {
            cert,
            key_pair: key,
        })
    }
}

/// The running authority: the intermediate and its key.
pub struct Ca {
    intermediate: Certificate,
    intermediate_key: KeyPair,
    intermediate_pem: String,
    root_pem: String,
    /// Whether the intermediate may sign site authorities (P6-T09).
    can_delegate: bool,
}

impl std::fmt::Debug for Ca {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the key, and never the whole certificate: this ends up in a
        // log line the first time somebody debugs an enrolment.
        f.write_str("Ca(<intermediate>)")
    }
}

/// One issued device certificate.
#[derive(Debug, Clone)]
pub struct Issued {
    pub certificate_pem: String,
    /// The intermediate, so a device can present a complete chain.
    pub chain_pem: String,
    /// The subject Canopy chose, for logs and for the test that says it is
    /// not the one that was asked for.
    pub subject: String,
    pub common_name: String,
    /// SHA-256 of the DER, in hex. What `device.cert_fingerprint` holds and
    /// what EMQX's authorisation hook looks up.
    pub fingerprint: String,
    pub not_after: OffsetDateTime,
}

impl Ca {
    /// # Errors
    /// If the PEM is not a certificate and key that belong together.
    pub fn load(
        intermediate_cert_pem: &str,
        intermediate_key_pem: &str,
        root_cert_pem: &str,
    ) -> Result<Self, CaError> {
        let key =
            KeyPair::from_pem(intermediate_key_pem).map_err(|e| CaError::Load(e.to_string()))?;
        let params = CertificateParams::from_ca_cert_pem(intermediate_cert_pem)
            .map_err(|e| CaError::Load(e.to_string()))?;
        // Path length 0 (or none at all) is an authority from before
        // P6-T09: a site authority under it would be rejected by any
        // validator, so it keeps signing devices directly.
        let can_delegate = matches!(
            params.is_ca,
            IsCa::Ca(BasicConstraints::Constrained(n)) if n >= 1
        );
        let cert = params
            .self_signed(&key)
            .map_err(|e| CaError::Load(e.to_string()))?;
        Ok(Self {
            intermediate: cert,
            intermediate_key: key,
            intermediate_pem: intermediate_cert_pem.to_owned(),
            root_pem: root_cert_pem.to_owned(),
            can_delegate,
        })
    }

    /// Can this intermediate make site authorities (P6-T09)? Not if it
    /// was made before them.
    #[must_use]
    pub fn can_delegate(&self) -> bool {
        self.can_delegate
    }

    /// A new certificate authority for one site, signed by the
    /// intermediate (P6-T09). It signs that site's devices and nothing
    /// that can sign in turn.
    ///
    /// # Errors
    /// If this intermediate cannot delegate, or signing fails.
    pub fn site_authority(&self, site: Uuid, now: OffsetDateTime) -> Result<SitePem, CaError> {
        if !self.can_delegate {
            return Err(CaError::Issue(
                "this intermediate predates site authorities (path length 0); \
                 devices are issued from it directly"
                    .to_owned(),
            ));
        }
        let mut params = CertificateParams::default();
        params.distinguished_name = dn("Tendrix Site CA", Some(&site.to_string()));
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        params.not_before = now;
        // No longer than the intermediate above it, and longer than any
        // device below it.
        params.not_after = now + time::Duration::days(INTERMEDIATE_LIFETIME_DAYS);
        let key = KeyPair::generate().map_err(|e| CaError::Issue(e.to_string()))?;
        let cert = params
            .signed_by(&key, &self.intermediate, &self.intermediate_key)
            .map_err(|e| CaError::Issue(e.to_string()))?;
        Ok(SitePem {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
        })
    }

    /// The root, for whatever has to trust this authority (EMQX's
    /// `cacertfile`, and a device's trust store).
    #[must_use]
    pub fn root_pem(&self) -> &str {
        &self.root_pem
    }

    /// Issue a device certificate from a CSR.
    ///
    /// The CSR is read for two things and two only: that it is signed by
    /// the key it carries — which is the only evidence the requester holds
    /// that key — and the public key itself. Its subject is discarded.
    ///
    /// # Errors
    /// If the CSR is unparseable or not properly self-signed, or signing
    /// fails.
    pub fn issue(
        &self,
        csr_pem: &str,
        device: Uuid,
        site: Uuid,
        now: OffsetDateTime,
    ) -> Result<Issued, CaError> {
        issue_leaf(
            csr_pem,
            device,
            site,
            now,
            (&self.intermediate, &self.intermediate_key),
            self.intermediate_pem.clone(),
        )
    }
}

/// A site authority as PEM, for storing (P6-T09).
#[derive(Clone)]
pub struct SitePem {
    pub cert_pem: String,
    pub key_pem: String,
}

impl std::fmt::Debug for SitePem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SitePem(<redacted>)")
    }
}

/// One site's certificate authority, loaded and ready to issue (P6-T09).
pub struct SiteCa {
    cert: Certificate,
    key: KeyPair,
    /// The site authority, then the intermediate: what a device presents.
    chain_pem: String,
}

impl std::fmt::Debug for SiteCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SiteCa(<site authority>)")
    }
}

impl SiteCa {
    /// # Errors
    /// If the PEM is not a certificate and key that belong together.
    pub fn load(cert_pem: &str, key_pem: &str, platform: &Ca) -> Result<Self, CaError> {
        let key = KeyPair::from_pem(key_pem).map_err(|e| CaError::Load(e.to_string()))?;
        let cert = CertificateParams::from_ca_cert_pem(cert_pem)
            .map_err(|e| CaError::Load(e.to_string()))?
            .self_signed(&key)
            .map_err(|e| CaError::Load(e.to_string()))?;
        Ok(Self {
            cert,
            key,
            // One newline between, whatever each arrived with: a PEM whose
            // END line runs into the next BEGIN is refused by OpenSSL, so by
            // every device and by the broker (found by `make canopy-check`).
            chain_pem: format!(
                "{}\n{}\n",
                cert_pem.trim_end(),
                platform.intermediate_pem.trim_end()
            ),
        })
    }

    /// Issue a device certificate under this site's authority, by the same
    /// rules as [`Ca::issue`].
    ///
    /// # Errors
    /// If the CSR is unparseable or not properly self-signed, or signing
    /// fails.
    pub fn issue(
        &self,
        csr_pem: &str,
        device: Uuid,
        site: Uuid,
        now: OffsetDateTime,
    ) -> Result<Issued, CaError> {
        issue_leaf(
            csr_pem,
            device,
            site,
            now,
            (&self.cert, &self.key),
            self.chain_pem.clone(),
        )
    }
}

fn issue_leaf(
    csr_pem: &str,
    device: Uuid,
    site: Uuid,
    now: OffsetDateTime,
    (issuer, issuer_key): (&Certificate, &KeyPair),
    chain_pem: String,
) -> Result<Issued, CaError> {
    // `from_pem` verifies the self-signature; a CSR that fails here is
    // somebody asking for a certificate over a key they do not hold.
    let request = CertificateSigningRequestParams::from_pem(csr_pem)
        .map_err(|e| CaError::Csr(e.to_string()))?;

    let mut params = CertificateParams::default();
    params.distinguished_name = dn(&device.to_string(), Some(&site.to_string()));
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyEncipherment,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    params.not_before = now;
    let not_after = now + time::Duration::days(LEAF_LIFETIME_DAYS);
    params.not_after = not_after;

    let certificate = params
        .signed_by(&request.public_key, issuer, issuer_key)
        .map_err(|e| CaError::Issue(e.to_string()))?;

    let fingerprint = fingerprint(certificate.der());

    Ok(Issued {
        certificate_pem: certificate.pem(),
        chain_pem,
        subject: format!("CN={device},OU={site}"),
        common_name: device.to_string(),
        fingerprint,
        not_after,
    })
}

/// SHA-256 of a certificate's DER, in lower-case hex. The same string EMQX
/// computes, so the two can be compared.
#[must_use]
pub fn fingerprint(der: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(der);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn dn(common_name: &str, organisational_unit: Option<&str>) -> DistinguishedName {
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, common_name);
    dn.push(DnType::OrganizationName, "Tendrix");
    if let Some(ou) = organisational_unit {
        dn.push(DnType::OrganizationalUnitName, ou);
    }
    dn
}

/// Canopy's Ed25519 command-signing key (CLD-003).
///
/// A separate type from [`crate::token::SigningKey`] although both are
/// Ed25519, because they are separate keys with separate lifetimes: hubs
/// pin *this* public half at enrolment and will not act on a command signed
/// by anything else, so rotating it means visiting every hub. The JWT key
/// can be changed any afternoon at the cost of logging everybody out.
#[derive(Clone)]
pub struct CommandKey {
    signing: ed25519_dalek::SigningKey,
}

impl std::fmt::Debug for CommandKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CommandKey(<redacted>)")
    }
}

impl CommandKey {
    /// # Errors
    /// If the string is not 64 hexadecimal characters.
    pub fn from_hex(hex: &str) -> Result<Self, CaError> {
        let hex = hex.trim();
        let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
        if hex.len() != 64 || !rest.is_empty() {
            return Err(CaError::Load(format!(
                "the command-signing key must be 64 hexadecimal characters; got {}",
                hex.len()
            )));
        }
        let mut seed = [0_u8; 32];
        for (slot, pair) in seed.iter_mut().zip(pairs) {
            let pair = std::str::from_utf8(pair).map_err(|_| {
                CaError::Load("the command-signing key is not hexadecimal".to_owned())
            })?;
            *slot = u8::from_str_radix(pair, 16).map_err(|_| {
                CaError::Load("the command-signing key is not hexadecimal".to_owned())
            })?;
        }
        Ok(Self {
            signing: ed25519_dalek::SigningKey::from_bytes(&seed),
        })
    }

    /// What a hub pins at enrolment.
    #[must_use]
    pub fn public_key_hex(&self) -> String {
        self.signing
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Sign a command (P3-T07 is what uses this).
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        use ed25519_dalek::Signer as _;
        self.signing.sign(message).to_bytes()
    }
}
