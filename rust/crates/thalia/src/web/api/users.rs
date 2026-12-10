//! UserController: /users and /users/{userId}/...
//! OWNER: wave-1 auth agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
