//! [`Config`]: the secret and the access rules for one set of live views.

use std::{num::NonZeroUsize, time::Duration};

/// The shortest secret accepted, in bytes. The size of an HMAC-SHA256 key.
const MIN_SECRET_LEN: usize = 32;

/// How long a page's session token stays valid unless [`Config::max_age`] says otherwise.
const DEFAULT_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The default for [`Config::max_frame_bytes`].
const DEFAULT_MAX_FRAME_BYTES: usize = 64 * 1024;
/// The default for [`Config::max_views_per_socket`].
const DEFAULT_MAX_VIEWS: usize = 8;
/// The default for [`Config::inbox_capacity`].
const DEFAULT_INBOX_CAPACITY: usize = 64;

/// The ways [`Config::new`] can refuse its arguments.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("the secret has {len} bytes, but at least {MIN_SECRET_LEN} are required")]
    /// The secret is shorter than an HMAC-SHA256 key.
    SecretTooShort {
        /// How many bytes were given.
        len: usize,
    },
}

/// Settings that every [`LiveRoutes`](crate::LiveRoutes) needs: the secret, the hosts that
/// may connect, and the limits.
#[derive(Clone, Debug)]
pub struct Config {
    pub(crate) secret: Vec<u8>,
    pub(crate) allowed_hosts: Vec<String>,
    pub(crate) max_age: Duration,
    pub(crate) max_frame_bytes: usize,
    pub(crate) max_views_per_socket: usize,
    pub(crate) inbox_capacity: usize,
}

impl Config {
    /// `secret` signs session tokens, so keep it private and the same on every instance.
    /// `allowed_hosts` are the hosts, with the port if it is not the default, that may
    /// open the WebSocket from a browser, such as `example.com` or `localhost:3000`.
    pub fn new(
        secret: impl Into<Vec<u8>>,
        allowed_hosts: impl IntoIterator<Item = impl Into<String>>,
    ) -> Result<Self, ConfigError> {
        let secret = secret.into();
        if secret.len() < MIN_SECRET_LEN {
            return Err(ConfigError::SecretTooShort { len: secret.len() });
        }
        Ok(Self {
            secret,
            allowed_hosts: allowed_hosts.into_iter().map(Into::into).collect(),
            max_age: DEFAULT_MAX_AGE,
            max_frame_bytes: DEFAULT_MAX_FRAME_BYTES,
            max_views_per_socket: DEFAULT_MAX_VIEWS,
            inbox_capacity: DEFAULT_INBOX_CAPACITY,
        })
    }

    /// Sets how long a token stays valid after its page was rendered. The default is a day.
    pub fn max_age(self, max_age: Duration) -> Self {
        Self { max_age, ..self }
    }

    /// Sets the largest WebSocket message the server accepts, in bytes. A larger one
    /// closes the socket. The default is 64 KiB.
    pub fn max_frame_bytes(self, limit: NonZeroUsize) -> Self {
        Self {
            max_frame_bytes: limit.get(),
            ..self
        }
    }

    /// Sets how many views one socket can have joined at once. A join beyond that is
    /// refused. The default is 8.
    pub fn max_views_per_socket(self, limit: NonZeroUsize) -> Self {
        Self {
            max_views_per_socket: limit.get(),
            ..self
        }
    }

    /// Sets how many client messages can wait for one view while it handles another.
    /// A view whose inbox is full is stopped, and its client joins again. The default is 64.
    pub fn inbox_capacity(self, limit: NonZeroUsize) -> Self {
        Self {
            inbox_capacity: limit.get(),
            ..self
        }
    }
}
