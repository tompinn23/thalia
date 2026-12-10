//! ItemController: /libraries/{libraryId}/items, /search/{query}, /items/{itemId}[/children
//! OWNER: /episodes|/files].|wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
