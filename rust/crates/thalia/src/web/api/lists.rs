//! ListController: /collections and /playlists (kind), their items; PUT /playlists/{listId}/items.
//! OWNER: wave-1 media-core agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
