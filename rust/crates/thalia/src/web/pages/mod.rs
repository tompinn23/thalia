//! The few server-rendered pages that remain without the LiveView UI (askama templates in
//! `templates/`): sign in / sign out (`/users/log-in`, `/users/log-out`), the OAuth consent page,
//! the device-code page (`/connect`), and first-run setup (`/setup`). Plain HTML forms.
//! OWNER: wave-1 auth agent.

use axum::Router;

use crate::state::AppState;

pub fn routes(_state: AppState) -> Router<AppState> {
    Router::new()
}
