//! Where each service keeps its state (spec 05, SEC-006).
//!
//! This module exists because the answer was previously written down twice:
//! once in each binary, which wrote flat into `/var/lib/tendrix`, and once in
//! each systemd unit's `ReadWritePaths`, which granted a per-service
//! subdirectory. The two never met. Under `ProtectSystem=strict` that meant
//! Cambium, Rings and hub-api could not open their databases at all, and
//! Heartwood — which only persists when something actually happens — started
//! cleanly and would have failed on its first valve, with its safety state
//! (HUB-012) silently unwritten.
//!
//! So the layout is stated once, here, and the units are checked against it.
//!
//! **One directory per service, never a shared one.** A service that could
//! write another's state could corrupt it, and a corrupt Heartwood state file
//! starts the hub locked out. The directories are mode 750, group `tendrix`,
//! so a service may *read* another's — which is how hub-api serves zones and
//! history — while only its owner may write.

use std::path::{Path, PathBuf};

/// The services that keep state on disk, by the name of their directory.
///
/// Also the name a unit's `ReadWritePaths` must grant, which is what makes
/// the two testable against each other.
pub const STATEFUL: &[&str] = &["vein", "heartwood", "cambium", "rings", "pollen", "api"];

/// One service's private directory: `<var>/<service>`.
#[must_use]
pub fn state_dir(var: &Path, service: &str) -> PathBuf {
    var.join(service)
}

/// Heartwood's saved safety posture (HUB-012).
///
/// Written on every change, atomically, and read on start. Losing it turns a
/// restart into a `StateLost` lockout; *failing to write* it is worse, because
/// nothing looks wrong until the hub restarts having forgotten a lockout.
#[must_use]
pub fn heartwood_state(var: &Path) -> PathBuf {
    state_dir(var, "heartwood").join("heartwood.state")
}

/// Zones, their state, approvals and the site switches (HUB-026).
#[must_use]
pub fn cambium_db(var: &Path) -> PathBuf {
    state_dir(var, "cambium").join("cambium.db")
}

/// The history (HUB-040).
#[must_use]
pub fn rings_db(var: &Path) -> PathBuf {
    state_dir(var, "rings").join("rings.db")
}

/// The API token table — hashes, never tokens (HUB-061).
#[must_use]
pub fn api_tokens(var: &Path) -> PathBuf {
    state_dir(var, "api").join("api-tokens")
}

/// The local API's TLS identity, generated on first boot (HUB-060).
#[must_use]
pub fn api_cert(var: &Path) -> PathBuf {
    state_dir(var, "api").join("hub-api.cert.der")
}

/// The private half of it, which never exists as PEM.
#[must_use]
pub fn api_key(var: &Path) -> PathBuf {
    state_dir(var, "api").join("hub-api.key.der")
}

/// The certificate Canopy issued this hub at enrolment, with its chain
/// (CLD-002).
#[must_use]
pub fn pollen_cert(var: &Path) -> PathBuf {
    state_dir(var, "pollen").join("device.crt")
}

/// The key its CSR was made with. Never leaves the hub, and never goes
/// to Canopy.
#[must_use]
pub fn pollen_key(var: &Path) -> PathBuf {
    state_dir(var, "pollen").join("device.key")
}

/// The authority this hub pins. A broker holding a certificate from
/// anyone else is refused, however valid that certificate is (HUB-050).
#[must_use]
pub fn pollen_canopy_root(var: &Path) -> PathBuf {
    state_dir(var, "pollen").join("canopy-root.crt")
}

/// The command key Canopy rotated this hub to (CLD-003, P6-T09). Absent
/// until the first rotation; while present, it is the key the hub pins,
/// and `canopy.toml`'s is the one it enrolled with.
#[must_use]
pub fn pollen_command_key(var: &Path) -> PathBuf {
    state_dir(var, "pollen").join("command.key")
}

/// Vein's service credentials: usernames, tokens and hashes (PRO-033).
#[must_use]
pub fn vein_credentials(var: &Path) -> PathBuf {
    state_dir(var, "vein").join("credentials")
}

/// One file per principal, which each unit's `LoadCredential` reads.
#[must_use]
pub fn vein_tokens(var: &Path) -> PathBuf {
    state_dir(var, "vein").join("tokens")
}

/// Every file a service writes, for the test that compares this module with
/// the units. Reads are not listed: a service may read another's directory
/// through group permissions, and only writes need `ReadWritePaths`.
#[must_use]
pub fn writes(var: &Path, service: &str) -> Vec<PathBuf> {
    match service {
        "vein" => vec![vein_credentials(var), vein_tokens(var)],
        "heartwood" => vec![heartwood_state(var)],
        "cambium" => vec![cambium_db(var)],
        "rings" => vec![rings_db(var)],
        // Written by enrolment rather than by the running service, but
        // listed because `ReadWritePaths` is about the directory and
        // enrolment happens as this user.
        "pollen" => vec![
            pollen_cert(var),
            pollen_key(var),
            pollen_canopy_root(var),
            pollen_command_key(var),
        ],
        "api" => vec![api_tokens(var), api_cert(var), api_key(var)],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything a service writes must be inside its own directory, or
    /// `ReadWritePaths` granting that directory is not enough and the service
    /// fails at runtime with a permission error.
    #[test]
    fn every_file_a_service_writes_is_inside_its_own_directory() {
        let var = Path::new("/var/lib/tendrix");
        for service in STATEFUL {
            let dir = state_dir(var, service);
            for path in writes(var, service) {
                assert!(
                    path.starts_with(&dir),
                    "{service} writes {}, which is outside {}",
                    path.display(),
                    dir.display()
                );
            }
        }
    }

    /// And every stateful service must actually declare what it writes, or
    /// the check above passes by having nothing to check.
    #[test]
    fn every_stateful_service_declares_what_it_writes() {
        let var = Path::new("/var/lib/tendrix");
        for service in STATEFUL {
            assert!(
                !writes(var, service).is_empty(),
                "{service} is listed as stateful but declares no files"
            );
        }
    }
}
