//! ImageController (API): /items/{itemId}/images/{kind}, /items/{itemId}/people/{index}/image.
//! OWNER: wave-2 scanner/metadata agent

use axum::Router;

use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
}
