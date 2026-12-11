//! Port of lib/thalia/media_tokens.ex: tokens for media URLs, the `?t=` that players which
//! can't send an `Authorization` header (HLS players, `<video>`, `<img>`, TVs, cast receivers,
//! mpv) carry instead.
//!
//! ```text
//! v1.<kid>.<grant>.<iat>.<uid>.<mac>
//! ```
//!
//! `grant` is one letter, `iat` the issue time in epoch seconds, `uid` the user, and `mac` the
//! first 128 bits of HMAC-SHA256 over `v1|grant|resource|iat|uid`, base64url. The resource
//! (which session or file) isn't in the token: it comes from the path, so a token works only on
//! the URLs it was issued for. It expires 24 hours after `iat`; an artwork token, issued as of
//! the start of the day (UTC) so image URLs stay the same all day and cache, after 48.
//!
//! A token here only fetches media, never calls the API, and an HMAC is cheap enough to check
//! on every segment. It's no JWT on purpose: one goes on every line of a playlist, so it's
//! short, and it never leaves the server that made it, so a symmetric key will do. The key is
//! derived from `secret_key_base` as Plug.Crypto.KeyGenerator derives it (PBKDF2-HMAC-SHA256,
//! 1000 iterations, 32 bytes, salt "thalia media tokens"); `kid` names it, so a changed secret
//! refuses old tokens as signed with an unknown key. Same key and format as the Elixir server,
//! so tokens it issued keep working.

use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, NaiveTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use regex::Regex;
use sha2::Sha256;

use crate::accounts::secret::{b64url, secure_compare, sha256};
use crate::db::models::User;
use crate::db::{Pool, Ts};

/// What a token opens: everything of one HLS session, one file's bytes (direct play), one
/// file's subtitles and fonts, one file's trickplay thumbnails, one file's chapter pictures, or
/// every item's artwork.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Grant {
    Session(String),
    File(i64),
    Subtitles(i64),
    Trickplay(i64),
    Chapters(i64),
    Images,
}

const LIFETIME_S: i64 = 24 * 3600;
const IMAGES_LIFETIME_S: i64 = 48 * 3600;
const CLOCK_SKEW_S: i64 = 60;
const MAC_BYTES: usize = 16;

static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v1\.[A-Za-z0-9_-]{1,64}\.[sftkci]\.\d{1,12}\.\d{1,18}\.[A-Za-z0-9_-]{22}$")
        .unwrap()
});

impl Grant {
    fn code(&self) -> &'static str {
        match self {
            Grant::Session(_) => "s",
            Grant::File(_) => "f",
            Grant::Subtitles(_) => "t",
            Grant::Trickplay(_) => "k",
            Grant::Chapters(_) => "c",
            Grant::Images => "i",
        }
    }

    fn resource(&self) -> String {
        match self {
            Grant::Session(id) => id.clone(),
            Grant::File(id) | Grant::Subtitles(id) | Grant::Trickplay(id) | Grant::Chapters(id) => {
                id.to_string()
            }
            Grant::Images => "*".into(),
        }
    }

    fn lifetime(&self) -> i64 {
        match self {
            Grant::Images => IMAGES_LIFETIME_S,
            _ => LIFETIME_S,
        }
    }

    /// The scope a token for this grant gives: artwork is browsing, the rest playback.
    pub fn scope(&self) -> &'static str {
        match self {
            Grant::Images => "library:read",
            _ => "playback",
        }
    }
}

/// Why a media token was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MediaTokenError {
    #[error("malformed media token")]
    Malformed,
    #[error("media token is not for this URL")]
    WrongUrl,
    #[error("media token signed with an unknown key")]
    UnknownKey,
    #[error("media token issued in the future")]
    FromTheFuture,
    #[error("media token expired")]
    Expired,
    #[error("account disabled")]
    Disabled,
    #[error("no such account")]
    NoAccount,
}

/// The derived key and its `kid`, per secret (derived once; PBKDF2 is slow on purpose).
/// (secret_key_base, kid, key).
type DerivedKeys = Vec<(String, String, [u8; 32])>;
static KEYS: LazyLock<Mutex<DerivedKeys>> = LazyLock::new(|| Mutex::new(vec![]));

/// The `kid` and key for a `secret_key_base`.
pub fn key(secret_key_base: &str) -> (String, [u8; 32]) {
    let mut keys = KEYS.lock().unwrap();
    if let Some((_, kid, key)) = keys.iter().find(|(s, _, _)| s == secret_key_base) {
        return (kid.clone(), *key);
    }
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(
        secret_key_base.as_bytes(),
        b"thalia media tokens",
        1000,
        &mut key,
    );
    let kid: String = b64url(sha256(key)).chars().take(8).collect();
    keys.push((secret_key_base.to_string(), kid.clone(), key));
    (kid, key)
}

fn mac(key: &[u8; 32], grant: &Grant, iat: i64, user_id: i64) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("any key length");
    m.update(format!("v1|{}|{}|{iat}|{user_id}", grant.code(), grant.resource()).as_bytes());
    let out = m.finalize().into_bytes();
    b64url(&out[..MAC_BYTES])
}

/// A token for `grant`, issued now to user `user_id`.
pub fn issue(secret_key_base: &str, grant: &Grant, user_id: i64) -> String {
    issue_at(secret_key_base, grant, user_id, Utc::now().timestamp())
}

fn issue_at(secret_key_base: &str, grant: &Grant, user_id: i64, iat: i64) -> String {
    let (kid, key) = key(secret_key_base);
    format!(
        "v1.{kid}.{}.{iat}.{user_id}.{}",
        grant.code(),
        mac(&key, grant, iat, user_id)
    )
}

/// User `user_id`'s token for every item's artwork, and when it expires: the same all day, so
/// image URLs made with it stay the same and cache.
pub fn issue_images(secret_key_base: &str, user_id: i64) -> (String, Ts) {
    let day = Utc::now()
        .date_naive()
        .and_time(NaiveTime::MIN)
        .and_utc()
        .timestamp();
    let expires = DateTime::from_timestamp(day + IMAGES_LIFETIME_S, 0).unwrap_or_default();
    (
        issue_at(secret_key_base, &Grant::Images, user_id, day),
        Ts::from(expires),
    )
}

/// The user a token was issued to, when it's valid for `grant` (what the request's path needs,
/// [`grant_for_path`]); else why not.
pub fn verify(secret_key_base: &str, token: &str, grant: &Grant) -> Result<i64, MediaTokenError> {
    use MediaTokenError::*;
    let (kid, key) = key(secret_key_base);
    if !SHAPE.is_match(token) {
        return Err(Malformed);
    }
    let parts: Vec<&str> = token.split('.').collect();
    let [_, token_kid, code, iat, user_id, token_mac] = parts.as_slice() else {
        return Err(Malformed);
    };
    if *code != grant.code() {
        return Err(WrongUrl);
    }
    if *token_kid != kid {
        return Err(UnknownKey);
    }
    let iat: i64 = iat.parse().map_err(|_| Malformed)?;
    let user_id: i64 = user_id.parse().map_err(|_| Malformed)?;
    // Compared as text, so a token has one spelling; in constant time, so how much of a guess
    // matched doesn't show in how long a refusal takes.
    if !secure_compare(token_mac, mac(&key, grant, iat, user_id)) {
        return Err(WrongUrl);
    }
    let now = Utc::now().timestamp();
    if iat > now + CLOCK_SKEW_S {
        return Err(FromTheFuture);
    }
    if now > iat + grant.lifetime() + CLOCK_SKEW_S {
        return Err(Expired);
    }
    Ok(user_id)
}

/// The user a token is valid for `grant` for, while their account still exists and isn't
/// disabled; else why not.
pub async fn authenticate(
    db: &Pool,
    secret_key_base: &str,
    token: &str,
    grant: &Grant,
) -> Result<User, MediaTokenError> {
    let user_id = verify(secret_key_base, token, grant)?;
    match crate::accounts::get_user(db, user_id).await {
        Ok(Some(u)) if !u.disabled => Ok(u),
        Ok(Some(_)) => Err(MediaTokenError::Disabled),
        Ok(None) => Err(MediaTokenError::NoAccount),
        Err(e) => {
            tracing::error!(error = %e, "media token: reading the user failed");
            Err(MediaTokenError::NoAccount)
        }
    }
}

static SESSION_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/v1/sessions/([0-9a-f-]{36})/[^/]+$").unwrap());
static FILE_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/v1/files/(\d{1,18})/stream$").unwrap());
static SUBTITLES_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/v1/files/(\d{1,18})/(?:subtitles|fonts)/[^/]+$").unwrap());
static TRICKPLAY_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/v1/files/(\d{1,18})/trickplay(?:/[^/]+)?$").unwrap());
static CHAPTERS_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/api/v1/files/(\d{1,18})/chapters/[^/]+$").unwrap());
static IMAGES_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^/api/v1/items/\d{1,18}/(?:images/[^/]+|people/\d{1,4}/image)$").unwrap()
});

/// The grant a media token on this path must carry; None where media tokens aren't accepted.
pub fn grant_for_path(path: &str) -> Option<Grant> {
    let id = |re: &Regex| -> Option<i64> { re.captures(path)?.get(1)?.as_str().parse().ok() };
    if let Some(c) = SESSION_PATH.captures(path) {
        return Some(Grant::Session(c[1].to_string()));
    }
    if let Some(n) = id(&FILE_PATH) {
        return Some(Grant::File(n));
    }
    if let Some(n) = id(&SUBTITLES_PATH) {
        return Some(Grant::Subtitles(n));
    }
    if let Some(n) = id(&TRICKPLAY_PATH) {
        return Some(Grant::Trickplay(n));
    }
    if let Some(n) = id(&CHAPTERS_PATH) {
        return Some(Grant::Chapters(n));
    }
    if IMAGES_PATH.is_match(path) {
        return Some(Grant::Images);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "test-secret-key-base-that-is-at-least-sixty-four-bytes-long-0123456789";

    #[test]
    fn derives_the_key_as_the_elixir_server_does() {
        // Computed with Python's hashlib (PBKDF2-HMAC-SHA256, 1000 iterations) and hmac.
        let (kid, key) = key(SECRET);
        assert_eq!(
            hex::encode(key),
            "29e2922879c65e13760136092db12b2538a7bf1016885a17f7dbd0d1b07e0003"
        );
        assert_eq!(kid, "WnoL5b75");
        assert_eq!(
            issue_at(SECRET, &Grant::File(42), 7, 1_700_000_000),
            "v1.WnoL5b75.f.1700000000.7.Np17-0k_jCtfko-3gSg5BA"
        );
    }

    #[test]
    fn verifies_only_for_its_url_and_time() {
        let token = issue(SECRET, &Grant::File(42), 7);
        assert_eq!(verify(SECRET, &token, &Grant::File(42)), Ok(7));
        assert_eq!(
            verify(SECRET, &token, &Grant::File(43)),
            Err(MediaTokenError::WrongUrl)
        );
        assert_eq!(
            verify(SECRET, &token, &Grant::Trickplay(42)),
            Err(MediaTokenError::WrongUrl)
        );
        assert_eq!(
            verify("another secret", &token, &Grant::File(42)),
            Err(MediaTokenError::UnknownKey)
        );
        assert_eq!(
            verify(SECRET, "nonsense", &Grant::File(42)),
            Err(MediaTokenError::Malformed)
        );
        let old = issue_at(SECRET, &Grant::File(42), 7, 1_700_000_000);
        assert_eq!(
            verify(SECRET, &old, &Grant::File(42)),
            Err(MediaTokenError::Expired)
        );
        let future = issue_at(SECRET, &Grant::File(42), 7, Utc::now().timestamp() + 600);
        assert_eq!(
            verify(SECRET, &future, &Grant::File(42)),
            Err(MediaTokenError::FromTheFuture)
        );
        let (images, expires) = issue_images(SECRET, 7);
        assert_eq!(verify(SECRET, &images, &Grant::Images), Ok(7));
        assert!(expires > Ts::now());
    }

    #[test]
    fn grants_for_paths() {
        let session = "0b5e7d4e-1f6c-4c43-9d4a-1234567890ab";
        assert_eq!(
            grant_for_path(&format!("/api/v1/sessions/{session}/main.m3u8")),
            Some(Grant::Session(session.into()))
        );
        assert_eq!(
            grant_for_path("/api/v1/files/3/stream"),
            Some(Grant::File(3))
        );
        assert_eq!(
            grant_for_path("/api/v1/files/3/subtitles/2.vtt"),
            Some(Grant::Subtitles(3))
        );
        assert_eq!(
            grant_for_path("/api/v1/files/3/fonts/1"),
            Some(Grant::Subtitles(3))
        );
        assert_eq!(
            grant_for_path("/api/v1/files/3/trickplay"),
            Some(Grant::Trickplay(3))
        );
        assert_eq!(
            grant_for_path("/api/v1/files/3/trickplay/0.jpg"),
            Some(Grant::Trickplay(3))
        );
        assert_eq!(
            grant_for_path("/api/v1/files/3/chapters/0.jpg"),
            Some(Grant::Chapters(3))
        );
        assert_eq!(
            grant_for_path("/api/v1/items/9/images/poster"),
            Some(Grant::Images)
        );
        assert_eq!(
            grant_for_path("/api/v1/items/9/people/2/image"),
            Some(Grant::Images)
        );
        assert_eq!(grant_for_path("/api/v1/items/9"), None);
        assert_eq!(grant_for_path("/api/v1/me"), None);
    }
}
