//! Session tokens: the session, the container id and the issue time, signed with HMAC-SHA256.
//!
//! A token is `base64url(claims).base64url(signature)`. It is signed, not encrypted.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::Sha256;

use crate::config::Config;

type HmacSha256 = Hmac<Sha256>;

#[derive(Serialize, Deserialize)]
struct Claims {
    /// The `id` of the container that the token was issued for.
    id: String,
    /// Milliseconds since the Unix epoch.
    issued_ms: u64,
    session: Box<RawValue>,
}

#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    #[error("the token is not two base64url parts joined by a dot")]
    Malformed,
    #[error("the signature does not match the claims")]
    BadSignature,
    #[error("the claims are not valid: {0}")]
    Claims(serde_json::Error),
    #[error("the token was issued for container {issued_for:?}, not {joined:?}")]
    WrongContainer { issued_for: String, joined: String },
    #[error("the token is {age:?} old, but the limit is {max_age:?}")]
    Expired { age: Duration, max_age: Duration },
}

/// Milliseconds since the Unix epoch, as tokens count time.
pub fn now_ms() -> u64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the system clock is after 1970");
    u64::try_from(since_epoch.as_millis()).expect("milliseconds fit in 64 bits")
}

fn mac(config: &Config) -> HmacSha256 {
    HmacSha256::new_from_slice(&config.secret).expect("HMAC accepts keys of any length")
}

/// Signs `session` for the container `id`, issued at `now_ms`.
pub fn sign(
    config: &Config,
    id: &str,
    session: Box<RawValue>,
    now_ms: u64,
) -> Result<String, serde_json::Error> {
    let claims = serde_json::to_vec(&Claims {
        id: id.to_owned(),
        issued_ms: now_ms,
        session,
    })?;
    let mut mac = mac(config);
    mac.update(&claims);
    let signature = mac.finalize().into_bytes();
    Ok(format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(claims),
        URL_SAFE_NO_PAD.encode(signature)
    ))
}

/// Checks `token` for the container `id` at `now_ms`, and returns its session.
pub fn verify(
    config: &Config,
    token: &str,
    id: &str,
    now_ms: u64,
) -> Result<Box<RawValue>, TokenError> {
    let (claims, signature) = token.split_once('.').ok_or(TokenError::Malformed)?;
    let claims = URL_SAFE_NO_PAD
        .decode(claims)
        .map_err(|_| TokenError::Malformed)?;
    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| TokenError::Malformed)?;
    let mut mac = mac(config);
    mac.update(&claims);
    mac.verify_slice(&signature)
        .map_err(|_| TokenError::BadSignature)?;

    let claims: Claims = serde_json::from_slice(&claims).map_err(TokenError::Claims)?;
    if claims.id != id {
        return Err(TokenError::WrongContainer {
            issued_for: claims.id,
            joined: id.to_owned(),
        });
    }
    let age = Duration::from_millis(now_ms.saturating_sub(claims.issued_ms));
    if age > config.max_age {
        return Err(TokenError::Expired {
            age,
            max_age: config.max_age,
        });
    }
    Ok(claims.session)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::new(vec![7; 32], ["localhost"])
            .expect("the secret is long enough")
            .max_age(Duration::from_secs(10))
    }

    fn session() -> Box<RawValue> {
        RawValue::from_string(r#"{"user":"ann"}"#.to_owned()).expect("valid JSON")
    }

    #[test]
    fn a_fresh_token_returns_its_session() {
        let token = sign(&config(), "phx-1", session(), 1_000).expect("signs");
        let verified = verify(&config(), &token, "phx-1", 2_000).expect("verifies");
        assert_eq!(verified.get(), r#"{"user":"ann"}"#);
    }

    #[test]
    fn bad_tokens_are_refused_with_their_reason() {
        let token = sign(&config(), "phx-1", session(), 1_000).expect("signs");
        let (_, signature) = token.split_once('.').expect("has two parts");
        let forged_claims = br#"{"id":"phx-1","issued_ms":1000,"session":{"user":"root"}}"#;
        let forged = format!("{}.{signature}", URL_SAFE_NO_PAD.encode(forged_claims));
        let other_secret = Config::new(vec![8; 32], ["localhost"]).expect("long enough");
        let errors: Vec<String> = [
            verify(&config(), "nodot", "phx-1", 2_000),
            verify(&config(), &forged, "phx-1", 2_000),
            verify(&other_secret, &token, "phx-1", 2_000),
            verify(&config(), &token, "phx-2", 2_000),
            verify(&config(), &token, "phx-1", 11_001),
        ]
        .into_iter()
        .map(|result| result.expect_err("is refused").to_string())
        .collect();
        assert_eq!(
            errors,
            [
                "the token is not two base64url parts joined by a dot",
                "the signature does not match the claims",
                "the signature does not match the claims",
                r#"the token was issued for container "phx-1", not "phx-2""#,
                "the token is 10.001s old, but the limit is 10s",
            ]
        );
    }
}
