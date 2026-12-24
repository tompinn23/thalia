//! The web UI, a Leptos app (`webapp/`): the files Trunk built, from the directory
//! `THALIA_WEB_APP_DIR` names, under `/app`, and its document for each of its pages.
//!
//! The files are public. The document needs a sign-in: the app calls `/api/v1` with the browser's session cookie, and loads the page
//! again when that stops working, which comes here and goes on to the sign-in page.

use std::path::PathBuf;

use anyhow::Context;
use axum::Router;
use axum::extract::{FromRef, OriginalUri, State};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;

use crate::error::ApiResult;
use crate::state::AppState;
use crate::web::auth::{AuthServices, Browser};
use crate::web::no_store;
use crate::web::pages::redirect;

/// What the document has where the session's CSRF token goes, for the forms (signing out).
const CSRF_PLACEHOLDER: &str = "{{ csrf }}";

#[derive(Clone)]
struct WebApp {
    auth: AuthServices,
    index: PathBuf,
}

impl FromRef<WebApp> for AuthServices {
    fn from_ref(app: &WebApp) -> Self {
        app.auth.clone()
    }
}

/// The app's pages (`webapp/src/main.rs`).
const PAGES: [&str; 15] = [
    "/",
    "/search",
    "/libraries/{id}",
    "/movies/{id}",
    "/shows/{id}",
    "/play/{id}",
    "/watch/{id}",
    "/collections",
    "/collections/{id}",
    "/playlists",
    "/playlists/{id}",
    "/account",
    "/account/{page}",
    "/admin",
    "/admin/{page}",
];

pub fn routes(state: &AppState) -> Router<AppState> {
    let dir = &state.config.web_app_dir;
    let app = WebApp {
        auth: state.auth.clone(),
        index: dir.join("index.html"),
    };
    let pages = PAGES
        .iter()
        .fold(Router::new(), |router, path| {
            router.route(path, get(document))
        })
        .layer(no_store())
        .with_state(app);
    Router::new()
        .merge(pages)
        .nest_service("/app", ServeDir::new(dir))
        .layer(CompressionLayer::new())
}

async fn document(
    State(app): State<WebApp>,
    OriginalUri(uri): OriginalUri,
    mut browser: Browser,
) -> ApiResult<Response> {
    if browser.user().is_none() {
        browser.session_mut().user_return_to = uri.path_and_query().map(|p| p.as_str().to_string());
        return Ok(browser.respond(redirect("/users/log-in")));
    }
    let html = tokio::fs::read_to_string(&app.index)
        .await
        .with_context(|| format!("reading the web app's {}", app.index.display()))?
        .replace(CSRF_PLACEHOLDER, &browser.csrf_token());
    Ok(browser.respond(Html(html)).into_response())
}

#[cfg(test)]
mod tests {
    use crate::testing;
    use crate::web::auth::test_support::{Client, location, user_fixture};

    #[tokio::test]
    async fn its_pages_need_a_sign_in_and_its_files_do_not() {
        let t = testing::app().await;
        std::fs::write(t.state.config.web_app_dir.join("app.js"), "start()").unwrap();

        let mut c = Client::new();
        assert_eq!(c.get(&t.state, "/app/app.js").await.text(), "start()");
        let refused = c.get(&t.state, "/movies/1").await;
        assert_eq!(location(&refused), "/users/log-in");

        let user = user_fixture(&t.state, "alice", "user").await;
        c.log_in(&t.state, &user).await;
        for path in ["/", "/movies/1", "/admin/users"] {
            let page = c.get(&t.state, path).await;
            assert_eq!(page.status, 200, "{path}");
            let html = page.text();
            assert!(html.contains("the app") && !html.contains("csrf"), "{path}");
            assert_eq!(page.header("cache-control"), "no-store");
        }
    }
}
