//! [`LiveRoutes`]: serves live views over HTTP and the WebSocket.

use std::sync::Arc;

use axum::{
    Router,
    extract::{Request, ws::WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri, header, request::Parts},
    response::{Html, IntoResponse, Response},
    routing::{any, get},
};
use futures_util::{FutureExt, future::BoxFuture};
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};
use tokio::sync::watch;

use crate::{
    Raw, Rendered, client,
    config::Config,
    html, html_file,
    params::{Location, ParamsError},
    raw,
    runtime::{
        socket::{self, StartView},
        view::{self, Opened, ViewFailure},
    },
    session,
    view::LiveView,
};

/// What a root layout receives: the HTML document around a view.
#[non_exhaustive]
pub struct Page<'a, S> {
    /// Set by the view's `.title` effect.
    pub title: Option<&'a str>,
    /// The tags that load the client, for the document's `<head>`.
    pub scripts: Raw,
    /// The view's container, for the document's `<body>`.
    pub content: Rendered,
    /// The session captured from this page's HTTP request.
    pub session: &'a S,
}

/// Builds the document around a view. Rendered on each page load and never updated.
pub type Layout<S> = fn(Page<'_, S>) -> Rendered;

/// Closes the WebSockets of a [`LiveRoutes`] so that their clients reconnect, which a
/// deploy needs because `axum::serve` waits for open sockets before it stops.
///
/// ```no_run
/// # use lv::{Config, LiveRoutes};
/// # async fn serve() -> Result<(), Box<dyn std::error::Error>> {
/// # let config = Config::new("a private secret of at least 32 bytes", ["localhost:3000"])?;
/// let routes = LiveRoutes::new(config, ());
/// let shutdown = routes.shutdown();
/// let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
/// axum::serve(listener, routes.into_router())
///     .with_graceful_shutdown(async move {
///         std::future::pending::<()>().await; // wait for a signal here
///         shutdown.start();
///     })
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Shutdown(Arc<watch::Sender<bool>>);

impl Shutdown {
    /// Closes every open socket with the close code 1012 (service restart), and refuses
    /// new ones. A browser connects again, to the next instance if there is one.
    pub fn start(&self) {
        self.0.send_replace(true);
    }
}

/// Builds the session from the HTTP request of a page load.
type SessionFn<S> = Arc<dyn Fn(&Parts) -> S + Send + Sync>;

/// A set of live views that share a root layout, a session type and dependencies.
///
/// [`LiveView`] has an example that builds one. The router it returns is an ordinary axum
/// router: merge it with other routes, or add routes to it.
///
/// `lv` reports through [`tracing`]: failed mounts, view failures, refused joins and
/// closed sockets are logged at `error` or `warn`, and handlers, renders and diffs run in
/// spans. Nothing is printed until the application installs a subscriber, such as
/// `tracing_subscriber::fmt()`, so without one a failing view leaves no trace.
pub struct LiveRoutes<A, S> {
    config: Config,
    app: A,
    session: SessionFn<S>,
    layout: Layout<S>,
    paths: Vec<String>,
    table: matchit::Router<LiveRoute>,
    shutdown: Shutdown,
}

/// One view, as both the page handler and the socket see it.
pub(crate) struct LiveRoute {
    pub view: &'static str,
    render: RenderPage,
    pub start: StartView,
}

type RenderPage = Box<
    dyn Fn(Location, Box<RawValue>) -> BoxFuture<'static, Result<PageContent, ViewFailure>>
        + Send
        + Sync,
>;

enum PageContent {
    Page {
        title: Option<String>,
        content: Rendered,
    },
    Redirect(String),
}

impl<A: Clone + Send + Sync + 'static> LiveRoutes<A, ()> {
    /// Views that need no session. Uses a plain HTML document as the root layout until
    /// [`layout`](Self::layout) sets one.
    pub fn new(config: Config, app: A) -> Self {
        Self::with_session(config, app, |_| ())
    }
}

impl<A: Clone + Send + Sync + 'static, S: Serialize + Send + Sync + 'static> LiveRoutes<A, S> {
    /// Views whose session `session` builds from the HTTP request of each page load, for
    /// example from a cookie. The session is signed into the page, not encrypted, and is
    /// checked again, but not rebuilt, when the browser connects.
    pub fn with_session(
        config: Config,
        app: A,
        session: impl Fn(&Parts) -> S + Send + Sync + 'static,
    ) -> Self {
        Self {
            config,
            app,
            session: Arc::new(session),
            layout: default_layout::<S>,
            paths: Vec::new(),
            table: matchit::Router::new(),
            shutdown: Shutdown(Arc::new(watch::channel(false).0)),
        }
    }

    /// A handle that closes this set's sockets on shutdown. See [`Shutdown`].
    pub fn shutdown(&self) -> Shutdown {
        self.shutdown.clone()
    }

    /// Sets the root layout for every view.
    pub fn layout(self, layout: Layout<S>) -> Self {
        Self { layout, ..self }
    }

    /// Serves view `V` at `path`.
    ///
    /// # Panics
    ///
    /// Panics if `path` is invalid or overlaps another view's path, as axum does.
    pub fn live<V: LiveView<App = A, Session = S>>(self, path: &str) -> Self {
        let render_app = self.app.clone();
        let start_app = self.app.clone();
        let route = LiveRoute {
            view: std::any::type_name::<V>(),
            render: Box::new(move |location, session| {
                render_page::<V>(render_app.clone(), location, session).boxed()
            }),
            start: Box::new(move |channels| view::run::<V>(start_app.clone(), channels).boxed()),
        };
        let mut table = self.table;
        if let Err(error) = table.insert(path, route) {
            panic!("cannot serve a live view at {path:?}: {error}");
        }
        let mut paths = self.paths;
        paths.push(path.to_owned());
        Self {
            paths,
            table,
            ..self
        }
    }

    /// Returns an axum router with the views' pages, the WebSocket and the client files.
    pub fn into_router(self) -> Router {
        let shared = Arc::new(Shared {
            config: self.config,
            table: self.table,
            closing: self.shutdown.0.subscribe(),
        });
        let pages = Arc::new(Pages {
            session: self.session,
            layout: self.layout,
        });
        let routes = self.paths.iter().fold(Router::new(), |router, path| {
            let (shared, pages) = (shared.clone(), pages.clone());
            router.route(
                path,
                get(move |request: Request| page(shared, pages, request)),
            )
        });
        routes
            .route(
                "/live/websocket",
                any(move |headers: HeaderMap, upgrade: WebSocketUpgrade| {
                    let shared = shared.clone();
                    async move {
                        if !origin_allowed(&headers, &shared.config.allowed_hosts) {
                            tracing::warn!(
                                origin = ?headers.get(header::ORIGIN),
                                "refusing a WebSocket from a foreign origin"
                            );
                            return StatusCode::FORBIDDEN.into_response();
                        }
                        if *shared.closing.borrow() {
                            return StatusCode::SERVICE_UNAVAILABLE.into_response();
                        }
                        let limit = shared.config.max_frame_bytes;
                        upgrade
                            .max_frame_size(limit)
                            .max_message_size(limit)
                            .on_upgrade(async move |websocket| {
                                socket::serve(websocket, shared).await;
                            })
                    }
                }),
            )
            .merge(client::router())
    }
}

/// What the socket and the views need, whatever the session type.
pub(crate) struct Shared {
    config: Config,
    table: matchit::Router<LiveRoute>,
    /// Turns `true` when the server shuts down.
    closing: watch::Receiver<bool>,
}

/// What only a page load needs.
struct Pages<S> {
    session: SessionFn<S>,
    layout: Layout<S>,
}

impl Shared {
    pub(crate) fn config(&self) -> &Config {
        &self.config
    }

    pub(crate) fn closing(&self) -> watch::Receiver<bool> {
        self.closing.clone()
    }

    /// Finds the view for a page URL, which may be absolute, as in a join. A path that
    /// is not valid UTF-8 once decoded is served by no view.
    pub(crate) fn find(&self, url: &str) -> Option<(&LiveRoute, Location)> {
        let uri: Uri = url.parse().ok()?;
        let found = self.table.at(uri.path()).ok()?;
        let path_params = found
            .params
            .iter()
            .map(|(name, value)| {
                let value = percent_encoding::percent_decode_str(value)
                    .decode_utf8()
                    .ok()?;
                Some((name.to_owned(), value.into_owned()))
            })
            .collect::<Option<Vec<_>>>()?;
        let location = Location {
            path_params,
            query: uri.query().unwrap_or_default().to_owned(),
        };
        Some((found.value, location))
    }
}

/// A browser sends `Origin` on every WebSocket handshake, so a request without one does
/// not come from a page that an attacker controls.
fn origin_allowed(headers: &HeaderMap, allowed_hosts: &[String]) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let own_host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok());
    let host = origin
        .to_str()
        .ok()
        .and_then(|origin| origin.parse::<Uri>().ok())
        .and_then(|origin| origin.authority().map(|authority| authority.to_string()));
    // The page's own host is always allowed, as Phoenix's `check_origin: :conn`.
    host.is_some_and(|host| {
        own_host.is_some_and(|own| own.eq_ignore_ascii_case(&host))
            || allowed_hosts
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(&host))
    })
}

async fn render_page<V: LiveView>(
    app: V::App,
    location: Location,
    session: Box<RawValue>,
) -> Result<PageContent, ViewFailure> {
    Ok(match view::mount::<V>(&app, &location, &session).await? {
        Opened::View { update, rendered } => PageContent::Page {
            title: view::title(&update.effects).map(str::to_owned),
            content: rendered,
        },
        Opened::Redirect(to) => PageContent::Redirect(to),
    })
}

#[derive(Debug, thiserror::Error)]
enum PageError {
    #[error("cannot encode the session: {0}")]
    Session(#[from] serde_json::Error),
    #[error("cannot make a container id: {0}")]
    Id(#[from] getrandom::Error),
    #[error("cannot redirect to {to:?}: {source}")]
    Redirect {
        to: String,
        source: header::InvalidHeaderValue,
    },
}

async fn page<S: Serialize + Send + Sync + 'static>(
    shared: Arc<Shared>,
    pages: Arc<Pages<S>>,
    request: Request,
) -> Response {
    let (parts, _) = request.into_parts();
    let Some((route, location)) = shared.find(&parts.uri.to_string()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let session = (pages.session)(&parts);
    let result = match to_raw_value(&session) {
        Ok(raw_session) => (route.render)(location, raw_session.clone())
            .await
            .map_err(Failure::View)
            .and_then(|content| {
                document(&shared.config, &pages, &session, raw_session, content)
                    .map_err(Failure::Page)
            }),
        Err(error) => Err(Failure::Page(error.into())),
    };
    match result {
        Ok(response) => response,
        Err(Failure::View(ViewFailure::Params(error))) => {
            tracing::warn!(view = route.view, %error, "refusing a page with bad parameters");
            (StatusCode::BAD_REQUEST, bad_params_message(&error)).into_response()
        }
        Err(Failure::View(failure)) => {
            tracing::error!(view = route.view, %failure, "mount failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(Failure::Page(error)) => {
            tracing::error!(view = route.view, %error, "could not build the page");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

enum Failure {
    View(ViewFailure),
    Page(PageError),
}

fn bad_params_message(error: &ParamsError) -> String {
    format!("Bad request: {error}")
}

/// The HTTP response for a mounted view: its page, or the redirect it asked for.
fn document<S>(
    config: &Config,
    pages: &Pages<S>,
    session: &S,
    raw_session: Box<RawValue>,
    content: PageContent,
) -> Result<Response, PageError> {
    let (title, content) = match content {
        PageContent::Page { title, content } => (title, content),
        PageContent::Redirect(to) => {
            let location = header::HeaderValue::try_from(to.as_str())
                .map_err(|source| PageError::Redirect { to, source })?;
            return Ok((StatusCode::FOUND, [(header::LOCATION, location)]).into_response());
        }
    };
    let id = format!("phx-{:016x}", getrandom::u64()?);
    let token = session::sign(config, &id, raw_session, session::now_ms())?;
    let container = html! {
        <div id={id} data-phx-main data-phx-session={token} data-phx-static="">
            {content}
        </div>
    };
    let document = (pages.layout)(Page {
        title: title.as_deref(),
        scripts: raw(client::SCRIPTS.as_str()),
        content: container,
        session,
    });
    Ok(Html(document.to_string()).into_response())
}

fn default_layout<S>(page: Page<'_, S>) -> Rendered {
    html_file!("src/layout.html")
}
