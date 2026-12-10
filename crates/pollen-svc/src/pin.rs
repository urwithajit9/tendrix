//! Which command key this hub pins, across restarts (CLD-003, P6-T09).
//!
//! Enrolment writes a key into `canopy.toml`, which Pollen cannot (and
//! should not) rewrite. A rotation from Canopy is written beside Pollen's
//! other state instead, and wins while it is there.

use std::path::Path;

use tendrix_hub_common::paths;

/// The key to pin: the rotated one if there is one, else the one this hub
/// enrolled with.
///
/// # Errors
/// If a rotated key is there but unreadable or not a key. That is an error
/// and not a fallback: going back to the enrolled key is the rollback a
/// rotation exists to prevent.
pub fn pinned(var: &Path, enrolled: &str) -> std::io::Result<String> {
    let path = paths::pollen_command_key(var);
    match std::fs::read_to_string(&path) {
        Ok(key) => {
            let key = key.trim().to_owned();
            if tendrix_command::Verifier::from_hex(&key).is_err() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{} is not an Ed25519 public key", path.display()),
                ));
            }
            Ok(key)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(enrolled.to_owned()),
        Err(e) => Err(e),
    }
}

/// Write the rotated key down, atomically: a power cut mid-write must leave
/// the old key or the new one, never half of either.
///
/// # Errors
/// If the file cannot be written.
pub fn persist(var: &Path, key: &str) -> std::io::Result<()> {
    let path = paths::pollen_command_key(var);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("key.new");
    {
        use std::io::Write as _;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(key.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, &path)
}
