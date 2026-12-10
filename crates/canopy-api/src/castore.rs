//! Where the device CA lives on disk (CLD-002).
//!
//! One directory, shared with EMQX read-only so it can verify the
//! certificates Canopy issued. Six files:
//!
//! | file | who needs it |
//! |---|---|
//! | `root.crt` | everything that has to trust Tendrix devices |
//! | `root.key` | **nobody on this machine.** Move it offline and delete it |
//! | `intermediate.crt` | sent to each device as its chain |
//! | `intermediate.key` | `canopy-api`, to sign with |
//! | `chain.pem` | EMQX's `cacertfile`: intermediate, then root |
//! | `command.key` | CLD-003's Ed25519 seed, shared by sites from before P6-T09 |
//! | `emqx.crt` / `emqx.key` | EMQX's own server certificate |
//! | `sites/<id>/` | each site's own command key and authority (P6-T09, `sitekeys`) |
//!
//! `root.key` is written here because a program cannot take a key offline
//! for you. `ca-init` says so, in those words, on the way out. Canopy never
//! reads it again.

use std::path::{Path, PathBuf};

use tendrix_canopy_common::sitekeys::{write_new, KeyError, SiteKeys};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::ca::{Ca, CaError, CaMaterial, CommandKey, SiteCa};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Ca(#[from] CaError),
    #[error(
        "there is no certificate authority in {0}. Run `canopy-api ca-init` \
         once, move root.key off this machine, and start again."
    )]
    Absent(PathBuf),
}

/// Everything `canopy-api` loads at startup.
#[derive(Debug)]
pub struct Loaded {
    pub ca: Ca,
    pub command_key: CommandKey,
}

#[must_use]
pub fn exists(dir: &Path) -> bool {
    dir.join("intermediate.key").is_file()
}

/// Create the authority. Refuses to overwrite one that is already there.
///
/// # Errors
/// If anything cannot be written, or one already exists.
pub fn init(
    dir: &Path,
    name: &str,
    mqtt_hosts: &[String],
    broker_api: (&str, &str),
) -> Result<CaMaterial, StoreError> {
    if exists(dir) {
        return Err(StoreError::Io {
            path: dir.join("intermediate.key"),
            source: std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "a certificate authority is already here; delete it deliberately \
                 if you mean to replace it, and remember that every device in \
                 the field trusts the old one",
            ),
        });
    }
    std::fs::create_dir_all(dir).map_err(|source| StoreError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    let material = CaMaterial::generate(name)?;
    let server = material.server_certificate(mqtt_hosts)?;

    write(dir, "root.crt", &material.root_cert_pem, 0o644)?;
    write(
        dir,
        "intermediate.crt",
        &material.intermediate_cert_pem,
        0o644,
    )?;
    // Leaf first, then the root: the order a TLS verifier walks.
    write(
        dir,
        "chain.pem",
        &format!(
            "{}{}",
            material.intermediate_cert_pem, material.root_cert_pem
        ),
        0o644,
    )?;
    write(dir, "emqx.crt", &server.cert.pem(), 0o644)?;

    // Signing material: canopy-api and nobody else. EMQX mounts this
    // directory read-only and these three are unreadable to it, which is
    // the division that matters — a compromised broker cannot issue a
    // certificate or sign a command.
    write(
        dir,
        "intermediate.key",
        &material.intermediate_key_pem,
        0o600,
    )?;
    write(dir, "command.key", &material.command_key_hex, 0o600)?;
    write(dir, "root.key", &material.root_key_pem, 0o600)?;

    // EMQX's own server key, which EMQX has to be able to read. It runs as
    // a different user from a different upstream image, so the choice is
    // this or coordinating uids across two projects' Dockerfiles. What it
    // costs is bounded: this volume is mounted into exactly two containers,
    // the key authenticates one listener, and replacing it is one
    // `ca-init` away.
    write(dir, "emqx.key", &server.key_pair.serialize_pem(), 0o644)?;

    // EMQX's management API key (P3-T07). It lives here because this is
    // the one directory both canopy-api and the broker can see, and it is
    // 0644 for the same reason emqx.key is: EMQX runs as another user.
    // What it guards is a publish endpoint on a private network, not the
    // CA.
    //
    // Passed in rather than read from the environment: a library function
    // that reaches into `std::env` is one the tests cannot call without
    // arranging a process-wide variable, and two of them stopped being
    // callable the moment this was added.
    let (api_key, api_secret) = broker_api;
    if api_secret.is_empty() {
        return Err(StoreError::Io {
            path: dir.join("emqx-api.key"),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "EMQX_API_SECRET is not set, so the downlink would have no way \
                 to publish a command",
            ),
        });
    }
    write(
        dir,
        "emqx-api.key",
        &format!("{api_key}:{api_secret}\n"),
        0o644,
    )?;

    Ok(material)
}

/// Load what `canopy-api` signs with. Never the root.
///
/// # Errors
/// If the authority is absent or unreadable.
pub fn load(dir: &Path) -> Result<Loaded, StoreError> {
    if !exists(dir) {
        return Err(StoreError::Absent(dir.to_path_buf()));
    }
    let intermediate_cert = read(dir, "intermediate.crt")?;
    let intermediate_key = read(dir, "intermediate.key")?;
    let root_cert = read(dir, "root.crt")?;
    let command = read(dir, "command.key")?;

    Ok(Loaded {
        ca: Ca::load(&intermediate_cert, &intermediate_key, &root_cert)?,
        command_key: CommandKey::from_hex(&command)?,
    })
}

/// The site's own certificate authority, made on first use (P6-T09).
///
/// `None` when the intermediate predates site authorities: devices are
/// then issued from it directly, as they always were, and `canopy-api`
/// says so at startup. Kept as one file, certificate then key, so two
/// enrolments racing for a new site cannot pair one's certificate with
/// the other's key.
///
/// # Errors
/// If the authority cannot be made, written or read.
pub fn site_ca(
    dir: &Path,
    ca: &Ca,
    site: Uuid,
    now: OffsetDateTime,
) -> Result<Option<SiteCa>, StoreError> {
    if !ca.can_delegate() {
        return Ok(None);
    }
    let path = SiteKeys::new(dir).site_dir(site).join("ca.pem");
    if !path.is_file() {
        let made = ca.site_authority(site, now)?;
        match write_new(&path, &format!("{}{}", made.cert_pem, made.key_pem)) {
            Ok(()) => {}
            // Somebody else made it first; theirs is the one.
            Err(KeyError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(KeyError::Io { path, source }) => return Err(StoreError::Io { path, source }),
            Err(e) => {
                return Err(StoreError::Io {
                    path,
                    source: std::io::Error::other(e.to_string()),
                })
            }
        }
    }
    let pem = std::fs::read_to_string(&path).map_err(|source| StoreError::Io {
        path: path.clone(),
        source,
    })?;
    let split = pem
        .find("-----END CERTIFICATE-----")
        .map_or(0, |i| i + "-----END CERTIFICATE-----".len());
    let (cert, key) = pem.split_at(split);
    Ok(Some(SiteCa::load(cert, key.trim_start(), ca)?))
}

/// Is the root key still here? `canopy-api` says so at every startup, since
/// the whole point of a two-level authority is that it is not.
#[must_use]
pub fn root_key_present(dir: &Path) -> bool {
    dir.join("root.key").is_file()
}

fn write(dir: &Path, name: &str, contents: &str, mode: u32) -> Result<(), StoreError> {
    use std::os::unix::fs::PermissionsExt as _;
    let path = dir.join(name);
    std::fs::write(&path, contents).map_err(|source| StoreError::Io {
        path: path.clone(),
        source,
    })?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).map_err(|source| {
        StoreError::Io {
            path: path.clone(),
            source,
        }
    })
}

fn read(dir: &Path, name: &str) -> Result<String, StoreError> {
    let path = dir.join(name);
    std::fs::read_to_string(&path).map_err(|source| StoreError::Io { path, source })
}
