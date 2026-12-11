//! The RSA keys tokens are signed with (`signing_keys`), stored as JWKs.
//!
//! A key is published (at `/oauth/jwks`) from when it's made, signs from `activates_at`, and
//! verifies until `retired_at`, which may be ahead: a retiring key verifies the tokens it signed
//! until they expire, while a newer one signs. There's always one key signing: the newest active
//! one; the first time a token is signed and there is none, one is made.
//!
//! [`Keys::rotate`]: a new key, published at once and signing `PUBLISH_AHEAD_SECONDS` later, so
//! verifiers have fetched it by the time tokens carry its `kid`; the old ones retire once the
//! last token they sign has expired. Immediately (for a key that got out), the new key signs at
//! once and the old ones stop verifying, so every token they signed stops working: apps refresh
//! theirs (refresh tokens aren't signed, so a leaked key doesn't touch them). Retired keys are
//! deleted.
//!
//! The private key is kept as JOSE wrote it: a JSON JWK with `kty`, `n`, `e`, `d`, `p`, `q`,
//! `dp`, `dq`, `qi` (base64url, big-endian, no leading zeros). Keys are read from the database on
//! every use.

use std::collections::BTreeMap;

use anyhow::{Context, anyhow};
use jsonwebtoken::{DecodingKey, EncodingKey};
use rsa::pkcs1::der::Encode;
use rsa::pkcs1::{EncodeRsaPrivateKey, RsaPrivateKeyRef, UintRef};
use serde_json::{Value, json};

use crate::accounts::secret::{b64url, b64url_decode, random_token};
use crate::db::models::SigningKey;
use crate::db::{Pool, Ts};
use crate::security::seconds_from_now;

const PUBLISH_AHEAD_SECONDS: i64 = 600;

/// The signing keys (a repository over `signing_keys`).
#[derive(Clone)]
pub struct Keys {
    db: Pool,
}

impl Keys {
    pub fn new(db: Pool) -> Self {
        Keys { db }
    }

    /// The key to sign with now: its `kid` and the private key.
    pub async fn signing_key(&self) -> anyhow::Result<(String, EncodingKey)> {
        let now = Ts::now();
        let key = sqlx::query_as::<_, SigningKey>(
            "SELECT * FROM signing_keys WHERE use = 'access_token' AND activates_at <= ? \
             AND (retired_at IS NULL OR retired_at > ?) ORDER BY activates_at DESC LIMIT 1",
        )
        .bind(now)
        .bind(now)
        .fetch_optional(&self.db)
        .await?;
        let key = match key {
            Some(k) => k,
            None => self.create_key().await?,
        };
        Ok((key.kid.clone(), encoding_key(&key.private_jwk)?))
    }

    /// The public key for `kid`, unless it's unknown or retired.
    pub async fn public_key(&self, kid: &str) -> anyhow::Result<Option<DecodingKey>> {
        let key = sqlx::query_as::<_, SigningKey>("SELECT * FROM signing_keys WHERE kid = ?")
            .bind(kid)
            .fetch_optional(&self.db)
            .await?;
        match key {
            Some(k) if !retired(&k, Ts::now()) => {
                let (n, e) = public_parts(&k.private_jwk)?;
                Ok(Some(DecodingKey::from_rsa_components(&n, &e)?))
            }
            _ => Ok(None),
        }
    }

    /// Every key that isn't retired, as a JWK Set (RFC 7517) for `/oauth/jwks`.
    pub async fn jwks(&self) -> anyhow::Result<Value> {
        let keys = sqlx::query_as::<_, SigningKey>(
            "SELECT * FROM signing_keys WHERE retired_at IS NULL OR retired_at > ? ORDER BY inserted_at",
        )
        .bind(Ts::now())
        .fetch_all(&self.db)
        .await?;
        let mut out = vec![];
        for key in keys {
            let (n, e) = public_parts(&key.private_jwk)?;
            out.push(
                json!({"kty": "RSA", "n": n, "e": e, "kid": key.kid, "use": "sig", "alg": key.alg}),
            );
        }
        Ok(json!({ "keys": out }))
    }

    /// Every key, newest first: signing, pending and retiring ones (retired ones are deleted).
    pub async fn list(&self) -> sqlx::Result<Vec<SigningKey>> {
        sqlx::query_as::<_, SigningKey>(
            "SELECT * FROM signing_keys ORDER BY inserted_at DESC, activates_at DESC",
        )
        .fetch_all(&self.db)
        .await
    }

    /// A new key, and the old ones retired: when the last token they sign has expired, or with
    /// `immediate` at once. Returns the new key's `kid`.
    pub async fn rotate(&self, immediate: bool) -> anyhow::Result<String> {
        let now = Ts::now();
        let activates_at = if immediate {
            now
        } else {
            seconds_from_now(PUBLISH_AHEAD_SECONDS)
        };
        let retire_at = if immediate {
            now
        } else {
            Ts::from(activates_at.0 + chrono::Duration::seconds(crate::oauth::ACCESS_TOKEN_TTL))
        };
        // Made before the transaction: generating a key takes a moment.
        let jwk = generate_jwk()?;
        let mut tx = self.db.begin().await?;
        // The old keys sign until the new one does, then verify what they signed until it expires.
        sqlx::query(
            "UPDATE signing_keys SET retired_at = ? WHERE retired_at IS NULL OR retired_at > ?",
        )
        .bind(retire_at)
        .bind(retire_at)
        .execute(&mut *tx)
        .await?;
        // Keys done verifying before now; those retired just now stay listed until the next.
        sqlx::query("DELETE FROM signing_keys WHERE retired_at < ?")
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let key = insert_key(&mut tx, jwk, activates_at).await?;
        tx.commit().await?;
        Ok(key.kid)
    }

    /// Makes a new 2048-bit RSA key that signs from now.
    pub async fn create_key(&self) -> anyhow::Result<SigningKey> {
        let jwk = generate_jwk()?;
        let mut conn = self.db.acquire().await?;
        insert_key(&mut conn, jwk, Ts::now()).await
    }
}

async fn insert_key(
    conn: &mut sqlx::SqliteConnection,
    jwk: String,
    activates_at: Ts,
) -> anyhow::Result<SigningKey> {
    Ok(sqlx::query_as::<_, SigningKey>(
        "INSERT INTO signing_keys (kid, use, alg, private_jwk, activates_at, inserted_at) \
         VALUES (?, 'access_token', 'RS256', ?, ?, ?) RETURNING *",
    )
    .bind(random_token(12))
    .bind(jwk)
    .bind(activates_at)
    .bind(Ts::now())
    .fetch_one(conn)
    .await?)
}

fn retired(key: &SigningKey, now: Ts) -> bool {
    matches!(key.retired_at, Some(at) if at <= now)
}

// ---- JWKs ----

const PRIVATE_FIELDS: [&str; 8] = ["n", "e", "d", "p", "q", "dp", "dq", "qi"];

/// A new RSA 2048 private key as JOSE's JSON JWK (keys sorted, as JOSE writes them).
pub fn generate_jwk() -> anyhow::Result<String> {
    let key = rsa::PrivateKey::new(&mut rand::rng(), 2048).map_err(|e| anyhow!("{e}"))?;
    let der = key.to_pkcs1_der().map_err(|e| anyhow!("{e}"))?;
    let parsed = RsaPrivateKeyRef::try_from(der.as_bytes()).map_err(|e| anyhow!("{e}"))?;
    let parts = [
        parsed.modulus,
        parsed.public_exponent,
        parsed.private_exponent,
        parsed.prime1,
        parsed.prime2,
        parsed.exponent1,
        parsed.exponent2,
        parsed.coefficient,
    ];
    let mut jwk: BTreeMap<&str, String> = BTreeMap::new();
    jwk.insert("kty", "RSA".into());
    for (name, value) in PRIVATE_FIELDS.iter().zip(parts) {
        jwk.insert(name, b64url(value.as_bytes()));
    }
    Ok(serde_json::to_string(&jwk)?)
}

fn jwk_fields(jwk: &str) -> anyhow::Result<BTreeMap<String, Value>> {
    let map: BTreeMap<String, Value> = serde_json::from_str(jwk).context("JWK isn't JSON")?;
    if map.get("kty").and_then(Value::as_str) != Some("RSA") {
        return Err(anyhow!("not an RSA JWK"));
    }
    Ok(map)
}

fn field(map: &BTreeMap<String, Value>, name: &str) -> anyhow::Result<Vec<u8>> {
    map.get(name)
        .and_then(Value::as_str)
        .and_then(b64url_decode)
        .ok_or_else(|| anyhow!("JWK has no {name}"))
}

/// `n` and `e`, base64url, as the JWK has them (the public half).
pub fn public_parts(jwk: &str) -> anyhow::Result<(String, String)> {
    let map = jwk_fields(jwk)?;
    // Re-encoded, so stray padding or leading zeros can't change what's published.
    Ok((
        b64url(strip_zeros(&field(&map, "n")?)),
        b64url(strip_zeros(&field(&map, "e")?)),
    ))
}

fn strip_zeros(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    &bytes[start..]
}

/// The private JWK as a key to sign with (via PKCS#1 DER).
pub fn encoding_key(jwk: &str) -> anyhow::Result<EncodingKey> {
    let map = jwk_fields(jwk)?;
    let values: Vec<Vec<u8>> = PRIVATE_FIELDS
        .iter()
        .map(|name| field(&map, name).map(|v| strip_zeros(&v).to_vec()))
        .collect::<anyhow::Result<_>>()?;
    let uint = |i: usize| UintRef::new(&values[i]).map_err(|e| anyhow!("{e}"));
    let key = RsaPrivateKeyRef {
        modulus: uint(0)?,
        public_exponent: uint(1)?,
        private_exponent: uint(2)?,
        prime1: uint(3)?,
        prime2: uint(4)?,
        exponent1: uint(5)?,
        exponent2: uint(6)?,
        coefficient: uint(7)?,
        other_prime_infos: None,
    };
    let der = key.to_der().map_err(|e| anyhow!("{e}"))?;
    Ok(EncodingKey::from_rsa_der(&der))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn keys() -> Keys {
        Keys::new(crate::db::connect_memory().await.unwrap())
    }

    fn kids(jwks: &Value) -> Vec<String> {
        let mut k: Vec<String> = jwks["keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["kid"].as_str().unwrap().to_string())
            .collect();
        k.sort();
        k
    }

    #[test]
    fn jwks_are_written_as_jose_writes_them() {
        let jwk = generate_jwk().unwrap();
        let map: serde_json::Map<String, Value> = serde_json::from_str(&jwk).unwrap();
        let keys: Vec<&str> = map.keys().map(String::as_str).collect();
        assert_eq!(keys, ["d", "dp", "dq", "e", "kty", "n", "p", "q", "qi"]);
        assert_eq!(map["e"], "AQAB");
        // 2048 bits.
        assert_eq!(
            b64url_decode(map["n"].as_str().unwrap()).unwrap().len(),
            256
        );
        encoding_key(&jwk).unwrap();
    }

    #[tokio::test]
    async fn a_rotation_publishes_the_new_key_first() {
        let keys = keys().await;
        let (old, _) = keys.signing_key().await.unwrap();
        let new = keys.rotate(false).await.unwrap();

        // Published ahead, the old key still signing and verifying.
        assert_eq!(keys.signing_key().await.unwrap().0, old);
        let mut both = vec![old.clone(), new.clone()];
        both.sort();
        assert_eq!(kids(&keys.jwks().await.unwrap()), both);
        assert!(keys.public_key(&old).await.unwrap().is_some());

        let listed = keys.list().await.unwrap();
        assert_eq!(listed.len(), 2);
        // Same second: newest first by activates_at.
        assert_eq!(listed[0].kid, new);
        assert!(listed[0].retired_at.is_none());
        assert_eq!(listed[1].kid, old);
        assert!(listed[1].retired_at.unwrap() > Ts::now());
    }

    #[tokio::test]
    async fn an_immediate_rotation_stops_the_old_keys() {
        let keys = keys().await;
        let (old, _) = keys.signing_key().await.unwrap();
        let pending = keys.rotate(false).await.unwrap();
        let leaked = keys.rotate(true).await.unwrap();

        assert_eq!(keys.signing_key().await.unwrap().0, leaked);
        assert!(keys.public_key(&old).await.unwrap().is_none());
        assert!(keys.public_key(&pending).await.unwrap().is_none());
        assert_eq!(kids(&keys.jwks().await.unwrap()), [leaked]);
    }
}
