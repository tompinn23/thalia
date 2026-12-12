//! Password hashes in pbkdf2_elixir's format (`Pbkdf2.hash_pwd_salt/1`, `Pbkdf2.verify_pass/2`),
//! so accounts made by the Elixir server sign in here and the other way round.
//!
//! The default ("modular") format is
//!
//! ```text
//! $pbkdf2-sha512$<rounds>$<salt>$<hash>
//! ```
//!
//! with a 16-byte random salt, a 64-byte PBKDF2-HMAC-SHA512 hash, and both in pbkdf2_elixir's
//! adapted base64 (Pbkdf2.Base64, passlib's "ab64"): the standard alphabet with `.` instead of
//! `+`, and no padding. 160_000 rounds, pbkdf2_elixir's default for SHA-512.
//!
//! Verification also takes `$pbkdf2-sha256$...` (32-byte hash) and the Django-style format
//! pbkdf2_elixir can write (`pbkdf2_sha512$<rounds>$<salt as text>$<standard base64 hash>`).
//!
//! The format was written from pbkdf2_elixir's documented behaviour, not checked against a hash
//! the Elixir server made; the tests pin it to vectors computed independently (Python hashlib).

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use sha2::{Sha256, Sha512};

use super::secret::{random_bytes, secure_compare};

/// pbkdf2_elixir's default for SHA-512; 1 in tests, for speed.
pub const DEFAULT_ROUNDS: u32 = if cfg!(test) { 1 } else { 160_000 };
const SALT_LEN: usize = 16;

/// Runs a hash or a check off the async workers: each takes a good while by design.
pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(work)
        .await
        .expect("password hashing doesn't panic")
}

/// A new hash with a random salt.
pub fn hash_pwd_salt(password: &str) -> String {
    hash_with_salt(password, &random_bytes(SALT_LEN), DEFAULT_ROUNDS)
}

/// The modular format for a given salt and rounds.
pub fn hash_with_salt(password: &str, salt: &[u8], rounds: u32) -> String {
    let hash = pbkdf2(password.as_bytes(), salt, Digest::Sha512, rounds);
    format!(
        "$pbkdf2-sha512${rounds}${}${}",
        ab64_encode(salt),
        ab64_encode(&hash)
    )
}

/// Whether `password` matches `stored`; false for anything that isn't a hash it knows.
pub fn verify_pass(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').filter(|s| !s.is_empty()).collect();
    let [alg, rounds, salt, hash] = parts.as_slice() else {
        return false;
    };
    let digest = if alg.contains("sha512") {
        Digest::Sha512
    } else {
        Digest::Sha256
    };
    let Ok(rounds) = rounds.parse::<u32>() else {
        return false;
    };
    if rounds == 0 {
        return false;
    }
    if alg.starts_with("pbkdf2-") {
        let Some(salt) = ab64_decode(salt) else {
            return false;
        };
        let computed = pbkdf2(password.as_bytes(), &salt, digest, rounds);
        secure_compare(ab64_encode(&computed), hash)
    } else if alg.starts_with("pbkdf2_") {
        let computed = pbkdf2(password.as_bytes(), salt.as_bytes(), digest, rounds);
        secure_compare(STANDARD.encode(computed), hash)
    } else {
        false
    }
}

/// Takes as long as checking a password, so a missing account doesn't
/// answer faster than a wrong password. Always false.
pub fn no_user_verify() -> bool {
    let _ = hash_pwd_salt("no user, no password");
    false
}

#[derive(Clone, Copy)]
enum Digest {
    Sha256,
    Sha512,
}

fn pbkdf2(password: &[u8], salt: &[u8], digest: Digest, rounds: u32) -> Vec<u8> {
    match digest {
        Digest::Sha512 => {
            let mut out = vec![0u8; 64];
            pbkdf2::pbkdf2_hmac::<Sha512>(password, salt, rounds, &mut out);
            out
        }
        Digest::Sha256 => {
            let mut out = vec![0u8; 32];
            pbkdf2::pbkdf2_hmac::<Sha256>(password, salt, rounds, &mut out);
            out
        }
    }
}

/// Standard base64, `.` for `+`, no padding.
fn ab64_encode(bytes: &[u8]) -> String {
    STANDARD_NO_PAD.encode(bytes).replace('+', ".")
}

fn ab64_decode(s: &str) -> Option<Vec<u8>> {
    STANDARD_NO_PAD.decode(s.replace('.', "+")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Computed with Python's hashlib.pbkdf2_hmac, independently of this code.
    const MODULAR: &str = "$pbkdf2-sha512$1000$AAECAwQFBgcICQoLDA0ODw$WK3jd5dFT.oadzKAqSX4rYafYG3G3tAaKfGwvvs.XFqfh5WXNPJvlJoud5J2U6AXn.P1PvYBDKqQX.3W/lNkXw";
    const DJANGO: &str =
        "pbkdf2_sha256$1000$saltysalt$P9hF0sYlFc9I4EpD8ifoIAenz35aoNDMQprOI2g4UqM=";

    #[test]
    fn writes_the_modular_format() {
        let salt: Vec<u8> = (0..16).collect();
        assert_eq!(hash_with_salt("hello world!", &salt, 1000), MODULAR);
    }

    #[test]
    fn verifies_both_formats() {
        assert!(verify_pass("hello world!", MODULAR));
        assert!(!verify_pass("hello world?", MODULAR));
        assert!(verify_pass("hello world!", DJANGO));
        assert!(!verify_pass("hello", DJANGO));
        assert!(!verify_pass("hello world!", "nonsense"));
        assert!(!verify_pass("hello world!", ""));
    }

    #[test]
    fn new_hashes_verify_and_are_salted() {
        let a = hash_pwd_salt("a long password");
        let b = hash_pwd_salt("a long password");
        assert_ne!(a, b);
        assert!(a.starts_with(&format!("$pbkdf2-sha512${DEFAULT_ROUNDS}$")));
        assert!(verify_pass("a long password", &a));
        assert!(!no_user_verify());
    }
}
