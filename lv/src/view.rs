//! The [`LiveView`] trait and the values its callbacks return.

use std::{fmt, future::Future, time::Duration};

use futures_util::{FutureExt, Stream, StreamExt, future::BoxFuture, stream::BoxStream};
use serde::{Serialize, de::DeserializeOwned};

use crate::{event::Event, rendered::Rendered};

/// A page whose state lives on the server.
///
/// Handlers take the state by value and return the next state in an [`Update`], together
/// with any effects to run.
///
/// A counter that adds on a click and once a second, served at `/counter/{start}`:
///
/// ```
/// use std::{convert::Infallible, time::Duration};
/// use lv::{Config, Event, LiveRoutes, LiveView, Mount, Mounted, Rendered, Update, ViewResult, html};
///
/// struct Counter {
///     count: i64,
/// }
///
/// #[derive(Event)]
/// enum CounterEvent {
///     Add { by: i64 },
///     Reset,
/// }
///
/// #[derive(serde::Deserialize)]
/// struct CounterParams {
///     start: i64,
/// }
///
/// struct Tick;
///
/// impl LiveView for Counter {
///     type App = ();
///     type Session = ();
///     type Params = CounterParams;
///     type Event = CounterEvent;
///     type Info = Tick;
///
///     async fn mount(cx: Mount<'_, Self>) -> ViewResult<Mounted<Self>> {
///         let state = Self { count: cx.params.start };
///         Ok(Update::new(state).every(Duration::from_secs(1), || Tick).into())
///     }
///
///     async fn handle_event(self, event: CounterEvent, _app: &()) -> ViewResult<Update<Self>> {
///         let count = match event {
///             CounterEvent::Add { by } => self.count + by,
///             CounterEvent::Reset => 0,
///         };
///         Ok(Update::new(Self { count }))
///     }
///
///     async fn handle_info(self, _tick: Tick, _app: &()) -> ViewResult<Update<Self>> {
///         Ok(Update::new(Self { count: self.count + 1 }))
///     }
///
///     fn render(&self) -> Rendered {
///         html! {
///             <main id="counter">
///                 <p id="count">"Count is " {self.count}</p>
///                 <button id="add" phx-click={CounterEvent::Add { by: 1 }}>"+1"</button>
///                 <button id="reset" phx-click={CounterEvent::Reset}>"Reset"</button>
///             </main>
///         }
///     }
/// }
///
/// let secret = "a private secret of at least 32 bytes";
/// let config = Config::new(secret, ["example.com"]).expect("the secret is long enough");
/// let app: axum::Router = LiveRoutes::new(config, ())
///     .live::<Counter>("/counter/{start}")
///     .into_router();
/// ```
pub trait LiveView: Sized + Send + Sync + 'static {
    /// Shared dependencies, such as a database pool.
    type App: Clone + Send + Sync + 'static;
    /// Per-user data captured from the HTTP request and carried in a signed token. It is
    /// readable by the user, so it must not hold secrets. See [`LiveRoutes::with_session`](crate::LiveRoutes::with_session).
    type Session: Serialize + DeserializeOwned + Send;
    /// Path and query parameters of the URL, decoded together. A path parameter wins over a
    /// query parameter of the same name. A view without parameters uses `()`.
    type Params: DeserializeOwned + Send;
    /// What the client can send. Implement it with `#[derive(Event)]`.
    type Event: Event;
    /// Messages from the server side: finished tasks, timers and subscriptions.
    /// A view with none uses [`std::convert::Infallible`].
    type Info: Send + 'static;

    /// Builds the first state. Runs once for the HTTP page load and again when the
    /// browser connects, so it must not have side effects.
    fn mount(cx: Mount<'_, Self>) -> impl Future<Output = ViewResult<Mounted<Self>>> + Send;

    /// Runs when the URL changes within this view, by `.patch` or a patch link. It does not
    /// run after `mount`. The default fails, so a view that patches must implement it.
    fn handle_params(
        self,
        params: Self::Params,
        app: &Self::App,
    ) -> impl Future<Output = ViewResult<Update<Self>>> + Send {
        let _ = (params, app);
        async { Err(NoHandleParams(std::any::type_name::<Self>()).into()) }
    }

    /// Handles an event from the client and returns the next state.
    fn handle_event(
        self,
        event: Self::Event,
        app: &Self::App,
    ) -> impl Future<Output = ViewResult<Update<Self>>> + Send;

    /// Handles a message from a task, timer or subscription and returns the next state.
    fn handle_info(
        self,
        info: Self::Info,
        app: &Self::App,
    ) -> impl Future<Output = ViewResult<Update<Self>>> + Send;

    /// Renders the state. Runs after every handler, and must have no side effects.
    fn render(&self) -> Rendered;
}

/// What [`LiveView::mount`] receives.
#[non_exhaustive]
pub struct Mount<'a, V: LiveView> {
    /// The shared dependencies.
    pub app: &'a V::App,
    /// The path and query parameters of the URL.
    pub params: V::Params,
    /// The session that was captured when the page was loaded.
    pub session: V::Session,
}

impl<'a, V: LiveView> Mount<'a, V> {
    pub(crate) fn new(app: &'a V::App, params: V::Params, session: V::Session) -> Self {
        Self {
            app,
            params,
            session,
        }
    }
}

/// A view that was patched without implementing [`LiveView::handle_params`].
#[derive(Debug, thiserror::Error)]
#[error("{0} was patched, but does not implement handle_params")]
pub struct NoHandleParams(&'static str);

/// The result of a view callback.
pub type ViewResult<T> = Result<T, ViewError>;

/// Any error from a view. Ends the view, which the client then mounts again.
pub struct ViewError(Box<dyn std::error::Error + Send + Sync>);

impl<E: std::error::Error + Send + Sync + 'static> From<E> for ViewError {
    fn from(error: E) -> Self {
        Self(Box::new(error))
    }
}

impl fmt::Debug for ViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl fmt::Display for ViewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The result of [`LiveView::mount`].
pub enum Mounted<V: LiveView> {
    /// Shows the view.
    View(Update<V>),
    /// Does a full page load of this URL instead of showing the view, for example to
    /// send a logged-out user to a login page. It is an HTTP 302 for a page request.
    Redirect(String),
}

impl<V: LiveView> From<Update<V>> for Mounted<V> {
    fn from(update: Update<V>) -> Self {
        Self::View(update)
    }
}

/// The next state of a view, and the effects to run after it.
pub struct Update<V: LiveView> {
    pub(crate) state: V,
    pub(crate) effects: Vec<Effect<V::Info>>,
}

pub(crate) enum Effect<I> {
    Start {
        /// Replaces whatever runs under this name.
        name: Option<&'static str>,
        work: Work<I>,
    },
    Cancel(&'static str),
    Title(String),
    PushEvent {
        name: String,
        payload: Result<serde_json::Value, serde_json::Error>,
    },
    Navigate(Navigation),
}

/// Where an update sends the client. The last one in an update wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Navigation {
    /// Change the URL and stay in this view.
    Patch(String),
    /// Switch to another live view over the same socket.
    Navigate(String),
    /// Do a full page load.
    Redirect(String),
}

/// Background work that delivers messages to [`LiveView::handle_info`].
pub(crate) enum Work<I> {
    Task(BoxFuture<'static, I>),
    Every {
        period: Duration,
        message: Box<dyn Fn() -> I + Send>,
    },
    Subscribe(BoxStream<'static, I>),
}

impl<V: LiveView> Update<V> {
    /// The next state, with no effects.
    pub fn new(state: V) -> Self {
        Self {
            state,
            effects: Vec::new(),
        }
    }

    fn with(self, effect: Effect<V::Info>) -> Self {
        let mut effects = self.effects;
        effects.push(effect);
        Self { effects, ..self }
    }

    fn start(self, name: Option<&'static str>, work: Work<V::Info>) -> Self {
        self.with(Effect::Start { name, work })
    }

    /// Runs a future and delivers its output to `handle_info`.
    ///
    /// The view handles one message at a time, so slow work belongs here rather than in
    /// a handler.
    pub fn task(self, future: impl Future<Output = V::Info> + Send + 'static) -> Self {
        self.start(None, Work::Task(future.boxed()))
    }

    /// Like [`task`](Self::task), replacing whatever runs under `name`. Messages from the
    /// replaced effect are dropped, including any already waiting.
    pub fn task_as(
        self,
        name: &'static str,
        future: impl Future<Output = V::Info> + Send + 'static,
    ) -> Self {
        self.start(Some(name), Work::Task(future.boxed()))
    }

    /// Delivers a message every `period`, starting one period from now.
    pub fn every(self, period: Duration, message: impl Fn() -> V::Info + Send + 'static) -> Self {
        self.start(None, every(period, message))
    }

    /// Like [`every`](Self::every), replacing whatever runs under `name`.
    pub fn every_as(
        self,
        name: &'static str,
        period: Duration,
        message: impl Fn() -> V::Info + Send + 'static,
    ) -> Self {
        self.start(Some(name), every(period, message))
    }

    /// Delivers every item of a stream, such as a broadcast channel.
    ///
    /// A [`BroadcastStream`](https://docs.rs/tokio-stream/latest/tokio_stream/wrappers/struct.BroadcastStream.html)
    /// yields an error instead of the messages a slow receiver missed. Here they are
    /// skipped, but mapping the error to an `Info` value that reloads the view's data is
    /// safer when a missed message would leave the page stale.
    ///
    /// ```
    /// use lv::{LiveView, Update};
    /// use tokio::sync::broadcast;
    /// use tokio_stream::{StreamExt, wrappers::BroadcastStream};
    ///
    /// fn watch<V: LiveView<Info = String>>(
    ///     update: Update<V>,
    ///     changes: &broadcast::Sender<String>,
    /// ) -> Update<V> {
    ///     update.subscribe(BroadcastStream::new(changes.subscribe()).filter_map(Result::ok))
    /// }
    /// ```
    pub fn subscribe(self, stream: impl Stream<Item = V::Info> + Send + 'static) -> Self {
        self.start(None, Work::Subscribe(stream.boxed()))
    }

    /// Like [`subscribe`](Self::subscribe), replacing whatever runs under `name`.
    pub fn subscribe_as(
        self,
        name: &'static str,
        stream: impl Stream<Item = V::Info> + Send + 'static,
    ) -> Self {
        self.start(Some(name), Work::Subscribe(stream.boxed()))
    }

    /// Stops the effect running under `name`, if any, and drops its waiting messages.
    pub fn cancel(self, name: &'static str) -> Self {
        self.with(Effect::Cancel(name))
    }

    /// Sets the page title.
    pub fn title(self, title: impl Into<String>) -> Self {
        self.with(Effect::Title(title.into()))
    }

    /// Changes the URL and stays in this view, which then runs `handle_params`.
    pub fn patch(self, url: impl Into<String>) -> Self {
        self.with(Effect::Navigate(Navigation::Patch(url.into())))
    }

    /// Switches to the live view at `url` over the same socket. A URL that no view in
    /// this `LiveRoutes` serves is loaded as a new page.
    pub fn navigate(self, url: impl Into<String>) -> Self {
        self.with(Effect::Navigate(Navigation::Navigate(url.into())))
    }

    /// Does a full page load of `url`.
    pub fn redirect(self, url: impl Into<String>) -> Self {
        self.with(Effect::Navigate(Navigation::Redirect(url.into())))
    }

    /// Sends an event to client hooks. The view fails if `payload` is not valid JSON.
    pub fn push_event(self, name: impl Into<String>, payload: impl Serialize) -> Self {
        self.with(Effect::PushEvent {
            name: name.into(),
            payload: serde_json::to_value(payload),
        })
    }
}

fn every<I>(period: Duration, message: impl Fn() -> I + Send + 'static) -> Work<I> {
    Work::Every {
        period,
        message: Box::new(message),
    }
}
