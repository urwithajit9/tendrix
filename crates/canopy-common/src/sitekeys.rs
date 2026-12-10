//! Per-site command keys, on disk (CLD-003, P6-T09).
//!
//! One Ed25519 key used to sign every command Canopy sent, and every hub
//! pinned it at enrolment. Hosted, that is one key whose leak reaches every
//! customer. Each site now has its own, beside the device CA:
//!
//! | file | what |
//! |---|---|
//! | `command.key` | the shared key from `ca-init`: sites from before P6-T09 |
//! | `sites/<id>/command.key` | the site's own key, once it has one |
//! | `sites/<id>/command.next.key` | a rotation in progress |
//! | `sites/<id>/command.rotation` | the id of the command carrying it |
//!
//! **A site without a key of its own signs with the shared one.** That is
//! the migration: its hubs pinned the shared key, and switching under them
//! would make every one refuse every command. Such a site moves to a key of
//! its own by the same rotation any site uses, which needs no visit.
//!
//! Here rather than in `canopy-api` because both it (enrolment hands the
//! public half over) and `canopy-workers` (the downlink signs) need it.
//! The files are 0600: EMQX mounts this directory and must not read them.

use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use tendrix_command::Signer;
use uuid::Uuid;

const KEY: &str = "command.key";
const NEXT: &str = "command.next.key";
const ROTATION: &str = "command.rotation";

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{0} is not a 32-byte hexadecimal Ed25519 seed")]
    NotAKey(PathBuf),
    #[error("site {0} is already rotating its command key; let that finish or abandon it")]
    AlreadyRotating(Uuid),
    #[error("site {0} has no rotation to finish")]
    NotRotating(Uuid),
}

/// The command keys under one CA directory.
#[derive(Debug, Clone)]
pub struct SiteKeys {
    dir: PathBuf,
}

impl SiteKeys {
    #[must_use]
    pub fn new(ca_dir: &Path) -> Self {
        Self {
            dir: ca_dir.to_path_buf(),
        }
    }

    /// Where a site's own key material lives — its command keys here, and
    /// the site's certificate authority beside them (`canopy-api`).
    #[must_use]
    pub fn site_dir(&self, site: Uuid) -> PathBuf {
        self.dir.join("sites").join(site.to_string())
    }

    /// The shared key every site used before P6-T09.
    ///
    /// # Errors
    /// If it is missing or not a key.
    pub fn global(&self) -> Result<Signer, KeyError> {
        load(&self.dir.join(KEY))
    }

    #[must_use]
    pub fn has_own(&self, site: Uuid) -> bool {
        self.site_dir(site).join(KEY).is_file()
    }

    /// The key to sign this site's commands with now: its own, or the
    /// shared one if it has never had its own.
    ///
    /// # Errors
    /// If the key is unreadable or broken. A broken site key is an error,
    /// not a reason to use the shared one: its hubs pinned the site's key
    /// and would refuse everything, with nothing to say why.
    pub fn current(&self, site: Uuid) -> Result<Signer, KeyError> {
        let own = self.site_dir(site).join(KEY);
        if own.is_file() {
            load(&own)
        } else {
            self.global()
        }
    }

    /// Give a site a key of its own, or return the one it has. Never
    /// replaces one: a hub may already have pinned it.
    ///
    /// # Errors
    /// If it cannot be written or read.
    pub fn create(&self, site: Uuid) -> Result<Signer, KeyError> {
        let path = self.site_dir(site).join(KEY);
        match write_new(&path, &new_seed_hex()) {
            Ok(()) => load(&path),
            Err(KeyError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                load(&path)
            }
            Err(e) => Err(e),
        }
    }

    /// Start a rotation: make the key the site will move to. Canopy keeps
    /// signing with [`SiteKeys::current`] until [`SiteKeys::promote`].
    ///
    /// # Errors
    /// If one is already in progress, or it cannot be written.
    pub fn begin_rotation(&self, site: Uuid) -> Result<Signer, KeyError> {
        let path = self.site_dir(site).join(NEXT);
        match write_new(&path, &new_seed_hex()) {
            Ok(()) => load(&path),
            Err(KeyError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                Err(KeyError::AlreadyRotating(site))
            }
            Err(e) => Err(e),
        }
    }

    /// The key a rotation in progress is moving to.
    ///
    /// # Errors
    /// If it is there but unreadable.
    pub fn next(&self, site: Uuid) -> Result<Option<Signer>, KeyError> {
        let path = self.site_dir(site).join(NEXT);
        if path.is_file() {
            load(&path).map(Some)
        } else {
            Ok(None)
        }
    }

    /// Sites with a rotation in progress.
    #[must_use]
    pub fn rotating(&self) -> Vec<Uuid> {
        let Ok(entries) = std::fs::read_dir(self.dir.join("sites")) else {
            return Vec::new();
        };
        let mut sites: Vec<Uuid> = entries
            .filter_map(Result::ok)
            .filter(|e| e.path().join(NEXT).is_file())
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect();
        sites.sort();
        sites
    }

    /// The command carrying a rotation to the site's hubs, once issued.
    #[must_use]
    pub fn rotation_command(&self, site: Uuid) -> Option<Uuid> {
        std::fs::read_to_string(self.site_dir(site).join(ROTATION))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// # Errors
    /// If it cannot be written.
    pub fn set_rotation_command(&self, site: Uuid, command: Uuid) -> Result<(), KeyError> {
        let path = self.site_dir(site).join(ROTATION);
        std::fs::write(&path, command.to_string()).map_err(|source| KeyError::Io { path, source })
    }

    /// Forget the command in flight, so the next pass issues a fresh one.
    ///
    /// # Errors
    /// If it cannot be removed.
    pub fn clear_rotation_command(&self, site: Uuid) -> Result<(), KeyError> {
        remove(&self.site_dir(site).join(ROTATION))
    }

    /// The hub has moved: sign with the new key from now on. An atomic
    /// rename, so there is no moment with no key.
    ///
    /// # Errors
    /// If there is no rotation, or the rename fails.
    pub fn promote(&self, site: Uuid) -> Result<(), KeyError> {
        let dir = self.site_dir(site);
        let next = dir.join(NEXT);
        if !next.is_file() {
            return Err(KeyError::NotRotating(site));
        }
        let path = dir.join(KEY);
        std::fs::rename(&next, &path).map_err(|source| KeyError::Io { path, source })?;
        self.clear_rotation_command(site)
    }

    /// Give up on a rotation; the current key stays.
    ///
    /// # Errors
    /// If the files cannot be removed.
    pub fn abandon(&self, site: Uuid) -> Result<(), KeyError> {
        let dir = self.site_dir(site);
        remove(&dir.join(NEXT))?;
        remove(&dir.join(ROTATION))
    }
}

fn load(path: &Path) -> Result<Signer, KeyError> {
    let hex = std::fs::read_to_string(path).map_err(|source| KeyError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Signer::from_hex(hex.trim()).map_err(|_| KeyError::NotAKey(path.to_path_buf()))
}

/// Create the file only if it does not exist, readable by its owner alone.
///
/// Written aside and then hard-linked into place, which fails if the name
/// is taken: two enrolments racing for a new site's first key both end up
/// with the same complete file, and neither can read a half-written one.
pub fn write_new(path: &Path, contents: &str) -> Result<(), KeyError> {
    let io = |source| KeyError::Io {
        path: path.to_path_buf(),
        source,
    };
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(io)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;

    let tmp = dir.join(format!(".new-{}", Uuid::new_v4()));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
        std::fs::hard_link(&tmp, path)
    })();
    let _ = std::fs::remove_file(&tmp);
    written.map_err(io)
}

fn remove(path: &Path) -> Result<(), KeyError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(KeyError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn new_seed_hex() -> String {
    use rand::RngCore as _;
    let mut seed = [0_u8; 32];
    rand::thread_rng().fill_bytes(&mut seed);
    seed.iter().map(|b| format!("{b:02x}")).collect()
}
