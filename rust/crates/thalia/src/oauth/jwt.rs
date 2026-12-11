//! RS256 JSON Web Tokens (RFC 7519).
//!
//! A JWT is three base64url parts joined by dots: a header (`alg`, `typ`, `kid`), the claims,
//! and a signature over the first two.
//!
//! [`verify`] checks the header and the signature only. Checking claims (`iss`, `aud`, `exp`
//! ...) is the caller's job, because what's right depends on the kind of token: see
//! `oauth::verify_access_token`.

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde_json::{Map, Value};

/// Signs `claims` with the private key, naming the key `kid`.
pub fn sign(
    claims: &Map<String, Value>,
    typ: &str,
    kid: &str,
    key: &EncodingKey,
) -> anyhow::Result<String> {
    let mut header = Header::new(Algorithm::RS256);
    header.typ = Some(typ.to_string());
    header.kid = Some(kid.to_string());
    Ok(jsonwebtoken::encode(&header, claims, key)?)
}

/// The header's `kid`, read before the signature is checked only to find the key; nothing in it
/// is trusted until [`verify`] says the token is genuine.
pub fn peek_kid(token: &str) -> Option<String> {
    jsonwebtoken::decode_header(token).ok()?.kid
}

/// Checks the signature with `key`, that `alg` is RS256 (and nothing else: no `none`, no HMAC
/// tricks where a forged token tells the verifier how to check it) and that `typ` is `typ`.
/// Returns the claims.
pub fn verify(token: &str, typ: &str, key: &DecodingKey) -> Option<Map<String, Value>> {
    let header = jsonwebtoken::decode_header(token).ok()?;
    if header.alg != Algorithm::RS256 || header.typ.as_deref() != Some(typ) {
        return None;
    }
    let mut validation = Validation::new(Algorithm::RS256);
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.validate_aud = false;
    validation.required_spec_claims.clear();
    let data = jsonwebtoken::decode::<Value>(token, key, &validation).ok()?;
    match data.claims {
        Value::Object(claims) => Some(claims),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounts::secret::b64url;
    use crate::oauth::keys::Keys;

    #[tokio::test]
    async fn refuses_tampered_tokens_and_other_kinds_of_token() {
        let keys = Keys::new(crate::db::connect_memory().await.unwrap());
        let (kid, key) = keys.signing_key().await.unwrap();
        let mut claims = Map::new();
        claims.insert("sub".into(), "1".into());
        let token = sign(&claims, "at+jwt", &kid, &key).unwrap();
        let public = keys
            .public_key(&peek_kid(&token).unwrap())
            .await
            .unwrap()
            .unwrap();

        assert_eq!(verify(&token, "at+jwt", &public).unwrap()["sub"], "1");
        // An id_token (typ JWT) mustn't pass as an access token, or the reverse.
        assert!(verify(&token, "JWT", &public).is_none());

        let parts: Vec<&str> = token.split('.').collect();
        let forged = b64url(r#"{"sub":"2"}"#);
        assert!(
            verify(
                &format!("{}.{forged}.{}", parts[0], parts[2]),
                "at+jwt",
                &public
            )
            .is_none()
        );
        assert!(verify("not a jwt", "at+jwt", &public).is_none());
        assert!(peek_kid("not a jwt").is_none());

        // alg none.
        let none_header = b64url(r#"{"alg":"none","typ":"at+jwt","kid":"x"}"#);
        let none = format!("{none_header}.{}.", parts[1]);
        assert!(verify(&none, "at+jwt", &public).is_none());
    }
}
