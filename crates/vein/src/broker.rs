//! Rendering Mosquitto's configuration and credentials, and running it.
//!
//! Vein is Mosquitto (DEC-023), so this module is the part Tendrix actually
//! writes: the configuration file, the two ACL files, the service credentials,
//! and the supervision of the broker process.
//!
//! The configuration is security-critical in a way ordinary config is not. Every
//! guarantee in [`crate::acl`] is enforced only because `mosquitto.conf` says
//! `per_listener_settings true`, points each listener at the right ACL file, and
//! refuses anonymous clients. A single missing line silently disables a rule.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use rand::RngCore as _;
use tendrix_hub_common::config::ConfigError;

use crate::acl::{Acl, Service};

/// The service listener. Loopback only (PRO-033).
pub const SERVICE_PORT: u16 = 1883;
/// The device listener, mutual TLS (HUB-030).
pub const DEVICE_PORT: u16 = 8883;

/// Mosquitto's own PBKDF2 iteration count for `$7$` hashes.
const PBKDF2_ITERATIONS: u32 = 101;
const SALT_LEN: usize = 12;
const HASH_LEN: usize = 64;
/// 32 bytes of randomness, base64 — comfortably beyond guessing.
const TOKEN_BYTES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum BrokerError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("could not generate credentials: {0}")]
    Crypto(String),
}

/// Where Vein keeps its files. Spec 05 puts configuration under `/etc/tendrix`
/// and state under `/var/lib/tendrix`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerPaths {
    pub conf_file: PathBuf,
    pub services_acl: PathBuf,
    pub devices_acl: PathBuf,
    pub passwd_file: PathBuf,
    /// The Tendrix device CA that signs every device certificate (CLD-002).
    pub device_ca: PathBuf,
    pub server_cert: PathBuf,
    pub server_key: PathBuf,
    pub persistence_dir: PathBuf,
}

impl BrokerPaths {
    /// The layout, rooted at `etc` and `var` (normally `/etc` and `/var/lib`).
    ///
    /// Everything sits under `mosquitto/` rather than `tendrix/`, which looks
    /// inconsistent with the rest of spec 05 and is deliberate: Debian and
    /// Ubuntu confine `/usr/sbin/mosquitto` with AppArmor, and the shipped
    /// profile grants read access to `/etc/mosquitto/*`,
    /// `/etc/mosquitto/conf.d/**`, `/etc/mosquitto/certs/**` and
    /// `/etc/mosquitto/ca_certificates/**`, plus one writable file under
    /// `/var/lib/mosquitto`. A broker pointed at `/etc/tendrix/vein/` simply
    /// reports "Unable to open config file" (DEVELOPMENT.md finding 22).
    ///
    /// Note the flat names: `/etc/mosquitto/*` matches direct children only, so
    /// a `tendrix/` subdirectory would be unreadable.
    #[must_use]
    pub fn under(etc: &Path, var: &Path) -> Self {
        let m = etc.join("mosquitto");
        Self {
            conf_file: m.join("tendrix.conf"),
            services_acl: m.join("tendrix-acl.services"),
            devices_acl: m.join("tendrix-acl.devices"),
            passwd_file: m.join("tendrix-passwd"),
            device_ca: m.join("ca_certificates/tendrix-device-ca.pem"),
            server_cert: m.join("certs/vein.pem"),
            server_key: m.join("certs/vein.key"),
            persistence_dir: var.join("mosquitto"),
        }
    }

    /// Where a deployed hub keeps these files.
    #[must_use]
    pub fn default_layout() -> Self {
        Self::under(Path::new("/etc"), Path::new("/var/lib"))
    }

    /// The paths the `tendrix-vein` binary uses, resolved from the
    /// environment.
    ///
    /// Deliberately **not** derived from `TENDRIX_ETC`. The hub's own
    /// configuration and the broker's files live in different places, and
    /// coupling them is how a deployed hub came to write
    /// `/etc/tendrix/mosquitto/tendrix.conf` — a path AppArmor forbids the
    /// broker from reading, with "Unable to open config file" as the only
    /// clue (DEVELOPMENT.md finding 22).
    ///
    /// `lookup` is the environment, taken as an argument so the resolution
    /// itself can be tested rather than only the constant it falls back to.
    #[must_use]
    pub fn from_env(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let etc = lookup("TENDRIX_BROKER_ETC").unwrap_or_else(|| "/etc".to_owned());
        let var = lookup("TENDRIX_BROKER_VAR").unwrap_or_else(|| "/var/lib".to_owned());
        Self::under(Path::new(&etc), Path::new(&var))
    }
}

/// Whether the device listener is configured at all.
///
/// Its certificate material does not exist until devices are provisioned
/// (P3-T04), and Mosquitto refuses to start when `cafile` names a file it
/// cannot read — so a hub on its first boot would have no broker, and
/// therefore no local API, and therefore no way to provision anything.
///
/// Kept as a decision the caller makes rather than a `Path::exists` inside
/// the renderer: rendering stays pure and testable, and the one place that
/// looks at the filesystem says so in its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceListener {
    Enabled,
    /// Left out, with a comment in the file explaining why.
    Disabled,
}

impl DeviceListener {
    /// Enabled exactly when every file the listener needs is present.
    #[must_use]
    pub fn for_paths(paths: &BrokerPaths) -> Self {
        if paths.device_ca.exists() && paths.server_cert.exists() && paths.server_key.exists() {
            Self::Enabled
        } else {
            Self::Disabled
        }
    }
}

/// Which ports the two listeners use, and what the device listener binds to.
///
/// [`Listeners::spec_default`] is the deployed configuration (HUB-030). Tests
/// override the ports so several brokers can run side by side, and bind the
/// device listener to loopback so a test never listens on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listeners {
    pub service_port: u16,
    pub device_port: u16,
    pub device_bind: String,
}

impl Listeners {
    /// The listeners the binary uses, resolved from the environment.
    ///
    /// A deployed hub sets none of these and gets [`Listeners::spec_default`].
    /// `make dev` and the chaos test set them so a whole hub can run on free
    /// ports beside a Mosquitto the developer already has on 1883, and bind
    /// the device listener to loopback so a test never listens on the network.
    #[must_use]
    pub fn from_env(lookup: impl Fn(&str) -> Option<String>) -> Self {
        let port =
            |key: &str, fallback: u16| lookup(key).and_then(|v| v.parse().ok()).unwrap_or(fallback);
        Self {
            service_port: port("TENDRIX_MQTT_PORT", SERVICE_PORT),
            device_port: port("TENDRIX_DEVICE_PORT", DEVICE_PORT),
            device_bind: lookup("TENDRIX_DEVICE_BIND").unwrap_or_else(|| "0.0.0.0".to_owned()),
        }
    }

    /// The ports spec 05 §5.3 and HUB-030 specify.
    #[must_use]
    pub fn spec_default() -> Self {
        Self {
            service_port: SERVICE_PORT,
            device_port: DEVICE_PORT,
            device_bind: "0.0.0.0".to_owned(),
        }
    }
}

impl Default for Listeners {
    fn default() -> Self {
        Self::spec_default()
    }
}

/// Renders `mosquitto.conf` for the deployed listeners (HUB-030).
///
/// # Errors
/// If `site_id` is not safe to put in a topic — the ACL files are generated from
/// it, so an unsafe id must stop the whole render rather than produce rules that
/// do not mean what they say.
pub fn render_conf(site_id: &str, paths: &BrokerPaths) -> Result<String, BrokerError> {
    // A fully provisioned hub: the shape the deployment tests assert.
    render_conf_with(
        site_id,
        paths,
        &Listeners::spec_default(),
        DeviceListener::Enabled,
    )
}

/// As [`render_conf`], with the listeners chosen by the caller.
///
/// # Errors
/// If `site_id` is not safe to put in a topic.
pub fn render_conf_with(
    site_id: &str,
    paths: &BrokerPaths,
    listeners: &Listeners,
    devices: DeviceListener,
) -> Result<String, BrokerError> {
    // Validates the site id, even though the prefix is not used in this file:
    // refusing here means `tendrix-vein` cannot start with an id that would
    // produce nonsense ACLs.
    let _ = Acl::for_site(site_id)?;

    let mut c = String::new();
    c.push_str(&format!(
        "# Vein — generated by tendrix-vein for site {site_id}. Do not edit.\n\
         #\n\
         # Two listeners with different security policies (HUB-030), which is why\n\
         # per_listener_settings is on: without it Mosquitto applies one global\n\
         # policy and both listeners would share an ACL file.\n\
         \n\
         per_listener_settings true\n\
         persistence true\n\
         persistence_location {persistence}\n\
         \n\
         # HUB-032: a reconnect storm must not drop queued QoS 1 messages. These\n\
         # two are global; max_connections is per-listener and appears in each\n\
         # block below — setting it here would configure the *default* listener\n\
         # and make Mosquitto open port 1883 as well.\n\
         max_queued_messages 5000\n\
         max_inflight_messages 200\n\
         \n\
         # Logging goes to systemd's journal via stderr; never log payloads.\n\
         log_dest stderr\n\
         log_type error\n\
         log_type warning\n\
         log_type notice\n\
         connection_messages true\n\
         \n\
         # ---- services: loopback only, token authentication (PRO-033) --------\n\
         listener {service_port} 127.0.0.1\n\
         max_connections 300\n\
         allow_anonymous false\n\
         password_file {passwd}\n\
         acl_file {services_acl}\n\
         \n\
",
        persistence = paths.persistence_dir.display(),
        service_port = listeners.service_port,
        passwd = paths.passwd_file.display(),
        services_acl = paths.services_acl.display(),
    ));

    if devices == DeviceListener::Enabled {
        c.push_str(&format!(
            "# ---- devices: mutual TLS, identity from the certificate (SEC-002) ---\n\
             # use_identity_as_username is what makes %u in the device ACL mean this\n\
             # certificate's common name; without it every device shares one identity\n\
             # and PRO-031 cannot be enforced.\n\
             listener {device_port} {device_bind}\n\
             max_connections 300\n\
             allow_anonymous false\n\
             cafile {ca}\n\
             certfile {cert}\n\
             keyfile {key}\n\
             require_certificate true\n\
             use_identity_as_username true\n\
             tls_version tlsv1.3\n\
             acl_file {devices_acl}\n",
            device_port = listeners.device_port,
            device_bind = listeners.device_bind,
            ca = paths.device_ca.display(),
            cert = paths.server_cert.display(),
            key = paths.server_key.display(),
            devices_acl = paths.devices_acl.display(),
        ));
    } else {
        c.push_str(&format!(
            "# ---- devices: not yet listening -------------------------------------\n\
             # No device certificate authority at {ca}, so there is nothing to\n\
             # authenticate a device against (SEC-002). The listener is left out\n\
             # rather than configured, because Mosquitto will not start with a\n\
             # cafile it cannot read, and a hub that will not start cannot be\n\
             # used to provision anything. Vein rewrites this file once the\n\
             # certificates exist.\n",
            ca = paths.device_ca.display(),
        ));
    }
    Ok(c)
}

/// Where Vein leaves each service's token for systemd to pick up.
///
/// One file per service rather than one shared file, and `LoadCredential` in
/// each unit rather than an `EnvironmentFile`: systemd reads these as root
/// and hands each one to a single service, so a token stays unreadable by
/// every other service even though they all run on the same machine. Sharing
/// one file would let any service speak as any other, and the per-principal
/// ACL is the only thing keeping Cambium from commanding a Stem (SAF-001).
#[must_use]
pub fn token_dir(var: &Path) -> PathBuf {
    var.join("vein/tokens")
}

/// Service tokens and the password file they hash into.
///
/// The tokens are handed to the services (through their unit files or a
/// root-only file); the hashes go to Mosquitto. Tokens are never written to the
/// password file and never logged (SEC-008).
#[derive(Debug, Clone)]
pub struct Credentials {
    entries: Vec<(Service, String, String)>,
}

impl Credentials {
    /// Generates a fresh token per service.
    ///
    /// # Errors
    /// If the hash cannot be computed.
    pub fn generate() -> Result<Self, BrokerError> {
        let mut entries = Vec::new();
        for s in Service::all() {
            let token = random_token();
            let hash = hash_password(&token)?;
            entries.push((s, token, hash));
        }
        Ok(Self { entries })
    }

    /// This service's token, to hand to the service itself.
    #[must_use]
    pub fn token(&self, service: Service) -> Option<&str> {
        self.entries
            .iter()
            .find(|(s, _, _)| *s == service)
            .map(|(_, t, _)| t.as_str())
    }

    /// The Mosquitto password file: usernames and PBKDF2 hashes only.
    #[must_use]
    pub fn password_file(&self) -> String {
        let mut out = String::new();
        for (service, _, hash) in &self.entries {
            out.push_str(service.username());
            out.push(':');
            out.push_str(hash);
            out.push('\n');
        }
        out
    }
}

fn random_token() -> String {
    let mut bytes = [0_u8; TOKEN_BYTES];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Hashes a token in Mosquitto's `$7$<iterations>$<salt>$<hash>` format
/// (PBKDF2-HMAC-SHA512, base64-encoded salt and digest).
///
/// # Errors
/// If PBKDF2 rejects the parameters.
pub fn hash_password(password: &str) -> Result<String, BrokerError> {
    let mut salt = [0_u8; SALT_LEN];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    let digest = pbkdf2_sha512(password.as_bytes(), &salt, PBKDF2_ITERATIONS)?;
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(format!(
        "$7${PBKDF2_ITERATIONS}${}${}",
        b64.encode(salt),
        b64.encode(digest)
    ))
}

/// Whether `password` matches a Mosquitto `$7$` hash.
///
/// Used by the tests and by `trowel` to check a token without restarting the
/// broker. The comparison is constant-time: a timing oracle on a hash comparison
/// is a real way to recover a credential.
#[must_use]
pub fn verify_password(hash: &str, password: &str) -> bool {
    let Some(rest) = hash.strip_prefix("$7$") else {
        return false;
    };
    let mut parts = rest.split('$');
    let (Some(iterations), Some(salt_b64), Some(digest_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(iterations) = iterations.parse::<u32>() else {
        return false;
    };
    let b64 = base64::engine::general_purpose::STANDARD;
    let (Ok(salt), Ok(expected)) = (b64.decode(salt_b64), b64.decode(digest_b64)) else {
        return false;
    };
    let Ok(actual) = pbkdf2_sha512(password.as_bytes(), &salt, iterations) else {
        return false;
    };
    use subtle::ConstantTimeEq as _;
    actual.ct_eq(expected.as_slice()).into()
}

fn pbkdf2_sha512(
    password: &[u8],
    salt: &[u8],
    iterations: u32,
) -> Result<[u8; HASH_LEN], BrokerError> {
    let mut out = [0_u8; HASH_LEN];
    pbkdf2::pbkdf2::<hmac::Hmac<sha2::Sha512>>(password, salt, iterations, &mut out)
        .map_err(|e| BrokerError::Crypto(e.to_string()))?;
    Ok(out)
}

/// Writes the configuration, both ACL files and the password file.
///
/// Credentials and ACLs are written with owner-only permissions: the password
/// file is a credential store, and a world-writable ACL file is an ACL an
/// attacker can rewrite.
///
/// # Errors
/// If a directory cannot be created or a file cannot be written.
pub fn write_all(
    site_id: &str,
    paths: &BrokerPaths,
    credentials: &Credentials,
) -> Result<(), BrokerError> {
    write_all_with(site_id, paths, credentials, &Listeners::spec_default())
}

/// Writes each service's token where its unit's `LoadCredential` expects it.
///
/// # Errors
/// If a file cannot be written.
pub fn write_tokens(dir: &Path, credentials: &Credentials) -> Result<(), BrokerError> {
    std::fs::create_dir_all(dir).map_err(|source| BrokerError::Io {
        path: dir.display().to_string(),
        source,
    })?;
    for service in Service::all() {
        let Some(token) = credentials.token(service) else {
            continue;
        };
        // Trowel is run by a person, not by systemd, so there is no root in
        // the middle to hand it the file — it is read directly by whoever is
        // in the `tendrix` group. Every other token stays owner-only, and
        // systemd passes those on.
        let mode = if service == Service::Trowel {
            0o640
        } else {
            0o600
        };
        write_private(&dir.join(service.username()), token.as_bytes(), mode)?;
    }
    Ok(())
}

/// As [`write_all`], with the listeners chosen by the caller.
///
/// # Errors
/// If a directory cannot be created or a file cannot be written.
pub fn write_all_with(
    site_id: &str,
    paths: &BrokerPaths,
    credentials: &Credentials,
    listeners: &Listeners,
) -> Result<(), BrokerError> {
    let acl = Acl::for_site(site_id)?;
    // The one place that looks at the filesystem to decide, so a hub whose
    // devices are not provisioned yet still gets a broker it can start.
    let conf = render_conf_with(site_id, paths, listeners, DeviceListener::for_paths(paths))?;

    for dir in [
        paths.conf_file.parent(),
        paths.persistence_dir.parent(),
        Some(paths.persistence_dir.as_path()),
    ]
    .into_iter()
    .flatten()
    {
        std::fs::create_dir_all(dir).map_err(|source| BrokerError::Io {
            path: dir.display().to_string(),
            source,
        })?;
    }

    write_private(&paths.conf_file, conf.as_bytes(), 0o644)?;
    write_private(
        &paths.services_acl,
        acl.services_acl_file().as_bytes(),
        0o640,
    )?;
    write_private(&paths.devices_acl, acl.devices_acl_file().as_bytes(), 0o640)?;
    write_private(
        &paths.passwd_file,
        credentials.password_file().as_bytes(),
        0o600,
    )?;
    Ok(())
}

/// Writes a file atomically with the given mode: temp file, then rename, so a
/// crash mid-write cannot leave the broker reading half an ACL.
fn write_private(path: &Path, bytes: &[u8], mode: u32) -> Result<(), BrokerError> {
    let io = |source: std::io::Error| BrokerError::Io {
        path: path.display().to_string(),
        source,
    };
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        f.set_permissions(std::fs::Permissions::from_mode(mode))
            .map_err(io)?;
    }
    f.write_all(bytes).map_err(io)?;
    f.sync_all().map_err(io)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(io)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Persisted credentials
// ---------------------------------------------------------------------------

/// Loads the service tokens, generating them on first boot.
///
/// They must persist: regenerating on every start would invalidate the tokens
/// the running services already hold, and every one of them would fail to
/// reconnect after a broker restart.
///
/// # Errors
/// If the file cannot be read or written, or a fresh set cannot be generated.
pub fn load_or_create_credentials(path: &Path) -> Result<Credentials, BrokerError> {
    let io = |source: std::io::Error| BrokerError::Io {
        path: path.display().to_string(),
        source,
    };
    match std::fs::read_to_string(path) {
        Ok(text) => Credentials::from_store(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let creds = Credentials::generate()?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(io)?;
            }
            write_private(path, creds.to_store().as_bytes(), 0o600)?;
            Ok(creds)
        }
        Err(e) => Err(io(e)),
    }
}

impl Credentials {
    /// `username token hash` per line. Owner-readable only; this holds secrets.
    #[must_use]
    pub fn to_store(&self) -> String {
        let mut out = String::from(
            "# Vein service credentials — generated by tendrix-vein.\n\
             # Secrets. Mode 0600, never logged, redacted by `trowel bundle` (SEC-008).\n",
        );
        for (service, token, hash) in &self.entries {
            out.push_str(&format!("{} {} {}\n", service.username(), token, hash));
        }
        out
    }

    /// # Errors
    /// If a line is malformed or names an unknown service.
    pub fn from_store(text: &str) -> Result<Self, BrokerError> {
        let mut entries = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split_whitespace();
            let (Some(user), Some(token), Some(hash), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(BrokerError::Crypto(format!(
                    "credentials line {} is malformed",
                    n + 1
                )));
            };
            let service = Service::all()
                .into_iter()
                .find(|s| s.username() == user)
                .ok_or_else(|| BrokerError::Crypto(format!("unknown service {user:?}")))?;
            entries.push((service, token.to_owned(), hash.to_owned()));
        }
        // A service without a credential cannot connect, which would look like a
        // broker fault rather than a missing line.
        for s in Service::all() {
            if !entries.iter().any(|(e, _, _)| *e == s) {
                return Err(BrokerError::Crypto(format!(
                    "no credential for {}",
                    s.username()
                )));
            }
        }
        Ok(Self { entries })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_malformed_hash_never_verifies() {
        for bad in [
            "",
            "plain",
            "$7$",
            "$7$101",
            "$7$101$salt",
            "$7$notanumber$c2FsdA==$aGFzaA==",
            "$6$101$c2FsdA==$aGFzaA==",
            "$7$101$!!!notbase64$aGFzaA==",
            "$7$101$c2FsdA==$aGFzaA==$extra",
        ] {
            assert!(
                !verify_password(bad, "anything"),
                "{bad:?} should not verify"
            );
        }
    }

    #[test]
    fn a_hash_round_trips() {
        let hash = hash_password("hunter2").expect("hash");
        assert!(verify_password(&hash, "hunter2"));
        assert!(!verify_password(&hash, "hunter3"));
        assert!(hash.starts_with("$7$101$"), "unexpected format: {hash}");
    }

    #[test]
    fn tokens_are_long_and_distinct() {
        let a = random_token();
        let b = random_token();
        assert_ne!(a, b);
        assert!(a.len() >= 40, "token too short: {}", a.len());
    }
}
