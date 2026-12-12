//! What Sonarr and Radarr sign in with to say files have changed (`web::api::hooks`). The
//! password is derived from `secret_key_base`, so it stays the same across restarts and nothing
//! stores it.

use std::sync::Arc;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::accounts::secret::{b64url, secure_compare};

#[derive(Clone)]
pub struct Webhooks {
    password: Arc<str>,
    url: Arc<str>,
}

impl Webhooks {
    pub fn new(secret_key_base: &str, issuer: &str) -> Self {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret_key_base.as_bytes())
            .expect("any key length");
        mac.update(b"thalia webhooks");
        Webhooks {
            password: b64url(mac.finalize().into_bytes()).into(),
            url: format!("{}/api/hooks/arr", issuer.trim_end_matches('/')).into(),
        }
    }

    /// The address to give Sonarr and Radarr.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn password(&self) -> &str {
        &self.password
    }

    pub fn accepts(&self, password: &str) -> bool {
        secure_compare(password, &*self.password)
    }
}
