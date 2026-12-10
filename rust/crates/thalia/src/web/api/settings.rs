//! SettingController: GET /settings, PUT /settings/{key}.
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
