//! [`Page`]: what each LiveView of the web UI implements, and [`Live`], which wraps it in the
//! app shell with the things every page shares: the viewer, the sidebar, flash messages, the
//! search box and the "⋯" menu's actions.

use std::convert::Infallible;
use std::future::Future;
use std::time::Duration;

use futures::future::BoxFuture;
use lv::{Event, EventError, EventValue, LiveView, Mount, Mounted, Rendered, Update, ViewResult};
use serde::de::DeserializeOwned;

use super::actions::ItemEvent;
use super::session::{Access, Viewer, WebSession};
use super::shell::{self, ShellEvent};
use crate::media::Library;
use crate::state::AppState;

/// Messages shown over the page until clicked away.
#[derive(Clone, Debug, Default)]
pub struct Flash {
    pub info: Option<String>,
    pub error: Option<String>,
}

impl Flash {
    pub fn info(&mut self, message: impl Into<String>) {
        *self = Flash {
            info: Some(message.into()),
            error: None,
        };
    }

    pub fn error(&mut self, message: impl std::fmt::Display) {
        *self = Flash {
            info: None,
            error: Some(message.to_string()),
        };
    }
}

/// What a page's handlers work with.
pub struct Cx<'a> {
    pub app: &'a AppState,
    pub viewer: &'a Viewer,
    pub flash: &'a mut Flash,
}

/// Where a handler sends the browser afterwards.
pub enum Go {
    Stay,
    Navigate(String),
    /// Changes the URL and runs [`Page::params`].
    Patch(String),
    /// A full page load.
    Redirect(String),
}

/// What loading a page found.
pub enum Loaded<P> {
    Show(P),
    /// The page is only a way to somewhere else.
    Redirect(String),
}

/// One page of the web UI.
pub trait Page: Sized + Send + Sync + 'static {
    type Params: DeserializeOwned + Send;
    type Event: Event;
    const ACCESS: Access = Access::User;
    /// How often [`Page::reload`] runs by itself, for pages showing work in progress.
    const REFRESH: Option<Duration> = None;

    fn load(
        cx: &mut Cx<'_>,
        params: Self::Params,
    ) -> impl Future<Output = ViewResult<Loaded<Self>>> + Send;

    fn handle(
        self,
        cx: &mut Cx<'_>,
        event: Self::Event,
    ) -> impl Future<Output = ViewResult<(Self, Go)>> + Send;

    /// The URL changed within the page.
    fn params(
        self,
        cx: &mut Cx<'_>,
        params: Self::Params,
    ) -> impl Future<Output = ViewResult<Self>> + Send {
        let _ = (cx, params);
        async move { Ok(self) }
    }

    /// Reads the data again, after something changed it.
    fn reload(self, cx: &mut Cx<'_>) -> impl Future<Output = ViewResult<Self>> + Send {
        let _ = cx;
        async move { Ok(self) }
    }

    /// Slow work the last event asked for, run beside the page; its result is handled as an
    /// event.
    fn work(&mut self) -> Option<BoxFuture<'static, Self::Event>> {
        None
    }

    fn title(&self) -> String;

    /// The URL the page is at, for the sidebar.
    fn path(&self) -> String;

    fn render(&self, viewer: &Viewer) -> Rendered;
}

/// For pages with no events of their own.
pub type NoEvent = Infallible;

/// What the browser can send any page.
pub enum LiveEvent<E> {
    Shell(ShellEvent),
    Item(ItemEvent),
    Page(E),
}

impl<E: Event> Event for LiveEvent<E> {
    fn decode(name: &str, value: EventValue<'_>) -> Result<Self, EventError> {
        match ShellEvent::decode(name, value) {
            Err(EventError::Unknown { .. }) => {}
            decoded => return decoded.map(LiveEvent::Shell),
        }
        match ItemEvent::decode(name, value) {
            Err(EventError::Unknown { .. }) => {}
            decoded => return decoded.map(LiveEvent::Item),
        }
        E::decode(name, value).map(LiveEvent::Page)
    }
}

/// What a page's own timers and tasks send it.
pub enum Message<E> {
    /// Time to [`Page::reload`].
    Tick,
    /// The result of [`Page::work`].
    Done(E),
}

/// A [`Page`] as a LiveView.
pub struct Live<P> {
    session: WebSession,
    viewer: Viewer,
    flash: Flash,
    libraries: Vec<Library>,
    /// None only while a handler holds it.
    page: Option<P>,
}

impl<P: Page> Live<P> {
    fn page(&self) -> &P {
        self.page.as_ref().expect("a page between handlers")
    }

    /// Takes the page out, with the context its handlers work with.
    fn split<'a>(&'a mut self, app: &'a AppState) -> (P, Cx<'a>) {
        let page = self.page.take().expect("a page between handlers");
        let cx = Cx {
            app,
            viewer: &self.viewer,
            flash: &mut self.flash,
        };
        (page, cx)
    }

    fn done(self, go: Go) -> Update<Self> {
        let title = self.page().title();
        let update = Update::new(self).title(title);
        match go {
            Go::Stay => update,
            Go::Navigate(to) => update.navigate(to),
            Go::Patch(to) => update.patch(to),
            Go::Redirect(to) => update.redirect(to),
        }
    }

    /// Looks the viewer up again. Where to send them if the session was revoked or the role
    /// the page needs was lost.
    async fn turned_away(&mut self, app: &AppState) -> ViewResult<Option<&'static str>> {
        let Some(viewer) = Viewer::load(app, &self.session).await? else {
            return Ok(Some("/users/log-in"));
        };
        if P::ACCESS == Access::Admin && !viewer.user.is_admin() {
            return Ok(Some("/"));
        }
        self.viewer = viewer;
        Ok(None)
    }
}

impl<P: Page> LiveView for Live<P> {
    type App = AppState;
    type Session = WebSession;
    type Params = P::Params;
    type Event = LiveEvent<P::Event>;
    type Info = Message<P::Event>;

    async fn mount(cx: Mount<'_, Self>) -> ViewResult<Mounted<Self>> {
        let Mount {
            app,
            params,
            session,
            ..
        } = cx;
        let Some(viewer) = Viewer::load(app, &session).await? else {
            return Ok(Mounted::Redirect("/users/log-in".into()));
        };
        if let Err(refusal) = viewer.check(P::ACCESS) {
            return Ok(Mounted::Redirect(refusal.path().into()));
        }
        let libraries = app.media.list_libraries().await?;
        let mut flash = Flash::default();
        let mut page_cx = Cx {
            app,
            viewer: &viewer,
            flash: &mut flash,
        };
        let page = match P::load(&mut page_cx, params).await? {
            Loaded::Show(page) => page,
            Loaded::Redirect(to) => return Ok(Mounted::Redirect(to)),
        };
        let title = page.title();
        let update = Update::new(Live {
            session,
            viewer,
            flash,
            libraries,
            page: Some(page),
        })
        .title(title);
        Ok(match P::REFRESH {
            Some(period) => update.every(period, || Message::Tick),
            None => update,
        }
        .into())
    }

    async fn handle_params(
        mut self,
        params: P::Params,
        app: &AppState,
    ) -> ViewResult<Update<Self>> {
        let (page, mut cx) = self.split(app);
        let page = page.params(&mut cx, params).await?;
        self.page = Some(page);
        Ok(self.done(Go::Stay))
    }

    async fn handle_event(
        mut self,
        event: LiveEvent<P::Event>,
        app: &AppState,
    ) -> ViewResult<Update<Self>> {
        if let Some(to) = self.turned_away(app).await? {
            return Ok(Update::new(self).redirect(to));
        }
        let (page, go) = match event {
            LiveEvent::Shell(ShellEvent::ClearFlash) => {
                self.flash = Flash::default();
                return Ok(Update::new(self));
            }
            LiveEvent::Shell(ShellEvent::NavSearch(search)) => {
                let to = super::helpers::search_path(&search.q);
                return Ok(Update::new(self).navigate(to));
            }
            LiveEvent::Item(action) => {
                let (page, mut cx) = self.split(app);
                if action.apply(&mut cx).await? {
                    (page.reload(&mut cx).await?, Go::Stay)
                } else {
                    (page, Go::Stay)
                }
            }
            LiveEvent::Page(event) => {
                let (page, mut cx) = self.split(app);
                page.handle(&mut cx, event).await?
            }
        };
        self.page = Some(page);
        // Libraries can have been added, renamed or removed.
        if P::ACCESS == Access::Admin {
            self.libraries = app.media.list_libraries().await?;
        }
        let work = self.page.as_mut().and_then(Page::work);
        let update = self.done(go);
        Ok(match work {
            Some(work) => update.task(async move { Message::Done(work.await) }),
            None => update,
        })
    }

    async fn handle_info(
        mut self,
        message: Message<P::Event>,
        app: &AppState,
    ) -> ViewResult<Update<Self>> {
        if let Some(to) = self.turned_away(app).await? {
            return Ok(Update::new(self).redirect(to));
        }
        let (page, mut cx) = self.split(app);
        let (page, go) = match message {
            Message::Tick => (page.reload(&mut cx).await?, Go::Stay),
            Message::Done(event) => page.handle(&mut cx, event).await?,
        };
        self.page = Some(page);
        Ok(self.done(go))
    }

    fn render(&self) -> Rendered {
        let page = self.page();
        shell::app(
            &self.viewer,
            &self.libraries,
            &page.path(),
            &self.flash,
            page.render(&self.viewer),
        )
    }
}
