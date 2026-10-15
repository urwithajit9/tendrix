//! Password hashing (CLD-010).
//!
//! Argon2id with the RustCrypto defaults, which follow OWASP's current
//! recommendation. The parameters are recorded in the PHC string beside each
//! hash rather than configured globally, so raising them later re-hashes
//! gradually as people log in instead of invalidating every account at once.

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::Argon2;

/// Short enough to be guessed. Eight is the floor most guidance agrees on,
/// and length is the only property worth enforcing — composition rules push
/// people towards `Passw0rd!`.
pub const MIN_LENGTH: usize = 8;

/// Argon2 reads the whole password, so an unbounded one is a free way to
/// occupy the API. 1024 bytes is far past any passphrase anybody types.
pub const MAX_LENGTH: usize = 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PasswordError {
    #[error("a password must be at least {MIN_LENGTH} characters")]
    TooShort,
    #[error("a password must be at most {MAX_LENGTH} characters")]
    TooLong,
    #[error("the password could not be hashed")]
    Hash,
}

/// Hash a password for storage, salt and all.
///
/// # Errors
/// If the password is outside [`MIN_LENGTH`]..=[`MAX_LENGTH`], or hashing
/// fails.
pub fn hash(password: &str) -> Result<String, PasswordError> {
    if password.len() < MIN_LENGTH {
        return Err(PasswordError::TooShort);
    }
    if password.len() > MAX_LENGTH {
        return Err(PasswordError::TooLong);
    }
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| PasswordError::Hash)
}

/// Does this password match that stored hash?
///
/// Returns `false` for anything that is not a hash at all, which is how a
/// locked account works: P3-T02's demo account stores `!`, the convention
/// `/etc/shadow` uses, and no password produces it.
#[must_use]
pub fn verify(password: &str, stored: &str) -> bool {
    if password.len() > MAX_LENGTH {
        return false;
    }
    let Ok(parsed) = PasswordHash::new(stored) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}
