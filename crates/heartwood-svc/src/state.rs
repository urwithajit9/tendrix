//! Heartwood's safety state on disk (HUB-012, SAF-010).
//!
//! Two rules, both about the same moment — the hub coming back after something
//! went wrong:
//!
//! * **Write atomically.** Temp file, fsync, rename. A power cut during a save
//!   must leave either the old snapshot or the new one, never a mixture.
//! * **If it cannot be read, start locked out.** Not "start fresh". The file is
//!   unreadable exactly when we cannot tell whether there was a leak, a stuck
//!   valve or a spent budget, and resuming watering on that basis is the worst
//!   outcome in the system. A person clears it after looking at the garden.
//!
//! The snapshot never restores a valve as open (guarantee 12 in the library), so
//! a restart always begins with everything shut.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use tendrix_heartwood::{Config, Heartwood, SafetySnapshot};
use tendrix_seed::msg::Action;
use tendrix_seed::time::Ts;

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("could not serialise the safety snapshot: {0}")]
    Encode(#[from] serde_json::Error),
}

/// How the hub came up.
#[derive(Debug)]
pub enum Restored {
    /// No state file: first boot.
    Fresh { heartwood: Heartwood },
    /// The saved state was read and applied.
    Resumed {
        heartwood: Heartwood,
        /// Emitted by the restore — closing valves that were open, supply off.
        actions: Vec<Action>,
        snapshot: SafetySnapshot,
    },
    /// The state file existed but could not be understood, so the hub is locked
    /// out with [`tendrix_seed::msg::Alarm::StateLost`] until a person resets it.
    LockedOut {
        heartwood: Heartwood,
        actions: Vec<Action>,
    },
}

/// The file at `/var/lib/tendrix/heartwood.state` (spec 05).
#[derive(Debug, Clone)]
pub struct StateFile {
    path: PathBuf,
}

impl StateFile {
    #[must_use]
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Writes the snapshot atomically.
    ///
    /// Called after every change (HUB-012), so it is on the hot path of every
    /// valve open and close — hence one `fsync` of the temp file and a rename,
    /// rather than anything more elaborate.
    ///
    /// # Errors
    /// If the snapshot cannot be serialised or the file cannot be written.
    pub fn save(&self, snapshot: &SafetySnapshot) -> Result<(), StateError> {
        let io = |source: std::io::Error| StateError::Io {
            path: self.path.display().to_string(),
            source,
        };
        if let Some(dir) = self.path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(io)?;
            }
        }
        let encoded = serde_json::to_vec(snapshot)?;
        let tmp = self.path.with_extension("state.tmp");

        let mut f = std::fs::File::create(&tmp).map_err(io)?;
        f.write_all(&encoded).map_err(io)?;
        // Without this the rename can land before the contents reach the disk,
        // and a power cut leaves an empty file — which then starts the hub
        // locked out on the next boot for no real reason.
        f.sync_all().map_err(io)?;
        drop(f);
        std::fs::rename(&tmp, &self.path).map_err(io)?;

        // Also sync the directory, so the rename itself is durable.
        if let Some(dir) = self.path.parent() {
            if let Ok(d) = std::fs::File::open(dir) {
                let _ = d.sync_all();
            }
        }
        Ok(())
    }

    /// Brings Heartwood up from whatever is on disk.
    ///
    /// # Errors
    /// Only if the file exists but cannot be *read* at all (a permissions or
    /// hardware problem). Unreadable *contents* are not an error here: they
    /// produce [`Restored::LockedOut`], because a service that fails to start
    /// is a restart loop, and a hub that is locked out at least tells someone.
    pub fn restore(&self, cfg: Config, now: Ts) -> Result<Restored, StateError> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::info!(path = %self.path.display(), "no saved state; first boot");
                return Ok(Restored::Fresh {
                    heartwood: Heartwood::new(cfg),
                });
            }
            Err(source) => {
                return Err(StateError::Io {
                    path: self.path.display().to_string(),
                    source,
                })
            }
        };

        match serde_json::from_str::<SafetySnapshot>(&text) {
            Ok(snapshot) => {
                let (heartwood, actions) = Heartwood::restore(cfg, &snapshot, now);
                tracing::info!(
                    locked = snapshot.lockout.is_some(),
                    wet = snapshot.wet_sensors.len(),
                    faulted = snapshot.faulted.len(),
                    "safety state restored"
                );
                Ok(Restored::Resumed {
                    heartwood,
                    actions,
                    snapshot,
                })
            }
            Err(e) => {
                // Deliberately loud: this is a state a person has to clear.
                tracing::error!(
                    path = %self.path.display(),
                    error = %e,
                    "safety state is unreadable; starting locked out (SAF-010)"
                );
                let (heartwood, actions) = Heartwood::start_locked(cfg);
                Ok(Restored::LockedOut { heartwood, actions })
            }
        }
    }
}
