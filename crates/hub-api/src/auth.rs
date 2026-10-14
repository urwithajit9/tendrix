//! Bearer tokens (HUB-061, SEC-002).
//!
//! A token on this API can open a valve and clear a safety lockout, and the API
//! listens on the home network where a guest's laptop or a compromised
//! television can reach it. Three things follow, and each is pinned by a test:
//!
//! * **Only hashes are kept.** A token is issued once, at pairing, and never
//!   needed again in the clear. Storing the hash means `tokens.json` leaking —
//!   to a backup, a support bundle (HUB-073), a stray `cat` — does not hand
//!   anyone the garden.
//! * **Comparison is constant time.** `==` on a secret returns as soon as two
//!   bytes differ, which is a practical way to recover one byte at a time.
//!   Hashing first makes the compared values a fixed 32 bytes whatever the
//!   candidate was; [`subtle`] makes the comparison itself branch-free.
//! * **Revocation is per token.** The app, the Console and Home Assistant each
//!   pair separately (HUB-063), so losing a phone must not sign the others out.

use std::collections::BTreeSet;
use std::path::Path;

use rand::RngCore as _;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

/// Bytes of entropy in a generated token. 32 bytes is far beyond guessing on a
/// LAN, and base64url-encodes to 43 characters — still short enough to be read
/// off a screen into Home Assistant's configuration.
const TOKEN_BYTES: usize = 32;

/// The set of tokens that may use this API, as hashes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tokens {
    hashes: BTreeSet<[u8; 32]>,
}

fn hash(token: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    // Domain-separated, so a hash from this table can never be mistaken for —
    // or replayed as — a hash of the same string from somewhere else.
    h.update(b"tendrix-api-token-v1\0");
    h.update(token.as_bytes());
    h.finalize().into()
}

impl Tokens {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mostly for tests and first boot.
    #[must_use]
    pub fn with(tokens: &[&str]) -> Self {
        let mut me = Self::new();
        for t in tokens {
            me.add(t);
        }
        me
    }

    pub fn add(&mut self, token: &str) {
        if !token.is_empty() {
            self.hashes.insert(hash(token));
        }
    }

    pub fn revoke(&mut self, token: &str) {
        self.hashes.remove(&hash(token));
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.hashes.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.hashes.len()
    }

    /// Whether this token is current.
    ///
    /// Every stored hash is compared even after a match, so the time taken
    /// says nothing about *which* token was presented or how many are stored.
    #[must_use]
    pub fn accepts(&self, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        let candidate = hash(token);
        let mut found = subtle::Choice::from(0u8);
        for known in &self.hashes {
            found |= known.ct_eq(&candidate);
        }
        found.into()
    }

    /// A fresh token, returned in the clear exactly once — at pairing.
    #[must_use]
    pub fn generate() -> String {
        let mut bytes = [0u8; TOKEN_BYTES];
        // `OsRng` rather than a seeded generator: this value is a credential,
        // and a reproducible credential is not one.
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        use base64::Engine as _;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    }

    /// Issues a token and records it. The caller shows the string to the person
    /// and then forgets it; only the hash stays.
    pub fn issue(&mut self) -> String {
        let token = Self::generate();
        self.add(&token);
        token
    }

    /// Short labels for the tokens on file, in the order they are stored.
    ///
    /// Enough to tell two tokens apart in `trowel pair --list` and to name one
    /// for revocation; not enough to be one. Deriving it here rather than in
    /// Trowel keeps the hashing in a single place — two crates computing the
    /// "same" fingerprint separately is how a revoke command stops matching.
    #[must_use]
    pub fn fingerprints(&self) -> Vec<String> {
        self.hashes.iter().map(short).collect()
    }

    /// Removes the token with this fingerprint. `false` if none matched, so a
    /// caller can tell "revoked" from "there was nothing to revoke".
    pub fn revoke_by_fingerprint(&mut self, fingerprint: &str) -> bool {
        let Some(found) = self
            .hashes
            .iter()
            .find(|h| short(h) == fingerprint)
            .copied()
        else {
            return false;
        };
        self.hashes.remove(&found)
    }

    /// Reads the hash table from disk. A missing file is an empty table, not an
    /// error: a hub that has never been paired has no tokens yet.
    ///
    /// # Errors
    /// If the file exists but cannot be read or parsed.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::new()),
            Err(e) => return Err(e),
        };
        let mut me = Self::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Ok(raw) = hex_decode(line) else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{}: {line:?} is not a token hash", path.display()),
                ));
            };
            me.hashes.insert(raw);
        }
        Ok(me)
    }

    /// Writes the hash table, readable only by the service user.
    ///
    /// # Errors
    /// If the file cannot be written.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut out = String::from("# Tendrix API token hashes. Not the tokens.\n");
        for h in &self.hashes {
            for b in h {
                out.push_str(&format!("{b:02x}"));
            }
            out.push('\n');
        }
        write_private(path, out.as_bytes())
    }
}

/// The fingerprint of a token, without needing the table.
#[must_use]
pub fn fingerprint(token: &str) -> String {
    short(&hash(token))
}

/// First five bytes of a hash, hex. Short enough to read out over the phone,
/// long enough that two tokens on one hub will not collide.
fn short(h: &[u8; 32]) -> String {
    h.iter().take(5).map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(s: &str) -> Result<[u8; 32], ()> {
    if s.len() != 64 {
        return Err(());
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let pair = bytes.get(i * 2..i * 2 + 2).ok_or(())?;
        let pair = core::str::from_utf8(pair).map_err(|_| ())?;
        *slot = u8::from_str_radix(pair, 16).map_err(|_| ())?;
    }
    Ok(out)
}

/// Writes through a temporary file so a crash never leaves a half-written
/// token table, readable by the hub's group and nobody else.
///
/// **Group-readable, and only this file.** `trowel pair` runs as root and
/// hub-api runs as `tendrix-api`, so a 0600 table written by the first is
/// unreadable by the second — a hub where pairing appears to work and every
/// request is then refused, which is what the first real install did. The
/// file holds SHA-256 hashes, and knowing a hash does not let you
/// authenticate, so letting the hub's own group read it costs nothing. The
/// tokens themselves, in Vein's directory, stay owner-only.
///
/// The group comes from the directory the file lives in, which the package
/// creates owned by the service. That way whoever writes the table — root,
/// or the service itself — leaves one the service can still read.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            f.set_permissions(std::fs::Permissions::from_mode(0o640))?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let Some(dir) = path.parent() {
            if let Ok(meta) = std::fs::metadata(dir) {
                // Best effort: an unprivileged process cannot give a file
                // away to a group it is not in, and does not need to — it
                // already created the file in that group.
                let _ = std::os::unix::fs::chown(&tmp, None, Some(meta.gid()));
            }
        }
    }
    std::fs::rename(&tmp, path)
}

/// Pulls the token out of an `Authorization` header.
///
/// Strict on purpose. `Bearer` with no token, a second word after the token, or
/// any other scheme is refused rather than salvaged: a header this API cannot
/// read exactly is a header it must not act on.
#[must_use]
pub fn bearer_token(header: &str) -> Option<&str> {
    let mut parts = header.split_ascii_whitespace();
    let scheme = parts.next()?;
    let token = parts.next()?;
    if parts.next().is_some() || !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() {
        return None;
    }
    Some(token)
}
