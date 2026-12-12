//! The pinned Phoenix JavaScript client, compiled into the crate.

use std::sync::LazyLock;

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha384};

use axum::{Router, http::header, response::IntoResponse, routing::get};

/// Version of the bundled `phoenix_live_view` client, reported to it on join.
pub const LIVEVIEW_VERSION: &str = "1.2.15";

const PHOENIX: &str = include_str!("client/phoenix.min.js");
const PHOENIX_LIVE_VIEW: &str = include_str!("client/phoenix_live_view.min.js");
const START: &str = include_str!("client/start.js");

/// Script tags that load and start the client, for the page's `<head>`. Each carries a
/// subresource-integrity hash of the file it loads, so the browser refuses a file that
/// was changed on the way, for example by a cache or a CDN in between.
pub static SCRIPTS: LazyLock<String> = LazyLock::new(|| {
    [
        ("phoenix.min.js", PHOENIX),
        ("phoenix_live_view.min.js", PHOENIX_LIVE_VIEW),
        ("start.js", START),
    ]
    .into_iter()
    .map(|(name, source)| {
        let hash = STANDARD.encode(Sha384::digest(source));
        format!(r#"<script defer src="/_lv/{name}" integrity="sha384-{hash}"></script>"#)
    })
    .collect()
});

/// Serves the files that [`SCRIPTS`] refers to.
pub fn router() -> Router {
    Router::new()
        .route("/_lv/phoenix.min.js", get(|| async { javascript(PHOENIX) }))
        .route(
            "/_lv/phoenix_live_view.min.js",
            get(|| async { javascript(PHOENIX_LIVE_VIEW) }),
        )
        .route("/_lv/start.js", get(|| async { javascript(START) }))
}

fn javascript(source: &'static str) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        source,
    )
}
