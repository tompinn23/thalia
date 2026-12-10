//! The OAuth 2 / OpenID Connect server's endpoints (ThaliaWeb.OAuth):
//! `/.well-known/openid-configuration`, `/.well-known/oauth-authorization-server`, `/oauth/jwks`
//! (cached 5 minutes), `/oauth/token`, `/oauth/device_authorization`, `/oauth/revoke`
//! (no-store), `/oauth/authorize` and `/oauth/device` (browser pages), `/oauth/userinfo` (bearer).
//! OWNER: wave-1 auth agent.

use axum::Router;

use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
}
