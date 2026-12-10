//! Small crypto helpers the sign-in code shares: random secrets, base64url, SHA-256 and a
//! constant-time comparison (Plug.Crypto.secure_compare).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use sha2::{Digest, Sha256};

/// `:crypto.strong_rand_bytes(n)`.
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; n];
    rand::rng().fill_bytes(&mut bytes);
    bytes
}

/// `Base.url_encode64(bytes, padding: false)`.
pub fn b64url(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).ok()
}

/// `:crypto.hash(:sha256, data)`.
pub fn sha256(data: impl AsRef<[u8]>) -> Vec<u8> {
    Sha256::digest(data.as_ref()).to_vec()
}

/// Plug.Crypto.secure_compare: false for different lengths, otherwise compares every byte.
pub fn secure_compare(a: impl AsRef<[u8]>, b: impl AsRef<[u8]>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A random URL-safe secret of `n` bytes: `Base.url_encode64(strong_rand_bytes(n), padding: false)`.
pub fn random_token(n: usize) -> String {
    b64url(random_bytes(n))
}
