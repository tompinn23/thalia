//! MeController: /me, /me/preferences, /me/continue, /me/history, /me/devices, /me/password, /me/sign-out.
//! OWNER: wave-1 auth agent (continue/history/preferences call media-core functions)

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
