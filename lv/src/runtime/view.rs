//! The task that runs one joined view: its state, last render and effects.

use std::{any::Any, collections::HashMap, future::Future, panic::AssertUnwindSafe, sync::Arc};

use futures_util::{FutureExt, StreamExt};
use serde_json::{Value, value::RawValue};
use tokio::{
    sync::mpsc,
    task::{AbortHandle, JoinError, JoinSet},
    time::{self, Instant, MissedTickBehavior},
};
use tracing::Instrument;

use crate::{
    client,
    diff::{self, Diff},
    event::{Event, EventError},
    params::{Location, ParamsError},
    protocol::{
        self, Changes, EmptyResponse, ErrorResponse, EventPayload, EventResponse, JoinResponse,
        Move, ReplyTo, Status,
    },
    rendered::Rendered,
    routes::Shared,
    view::{Effect, LiveView, Mount, Mounted, Navigation, Update, ViewError, Work},
};

/// How many messages from effects can wait for a view.
const INFO_CAPACITY: usize = 64;

/// How many times in a row `handle_params` may patch again before the view fails.
const MAX_PATCHES: usize = 8;

/// A message from the socket task to a view.
#[derive(Debug)]
pub(crate) enum Request {
    Event {
        reply_to: ReplyTo,
        payload: EventPayload,
    },
    /// The client followed a patch link to a URL that this view serves.
    Patch {
        reply_to: ReplyTo,
        location: Location,
    },
    Leave {
        reply_to: ReplyTo,
    },
}

impl Request {
    pub fn reply_to(&self) -> &ReplyTo {
        match self {
            Self::Event { reply_to, .. }
            | Self::Patch { reply_to, .. }
            | Self::Leave { reply_to } => reply_to,
        }
    }
}

/// What a view task needs from its socket.
pub(crate) struct Channels {
    /// The `phx_join` frame that started the view.
    pub join: ReplyTo,
    /// Where the join asked to be mounted.
    pub location: Location,
    /// The session from the join's verified token.
    pub session: Box<RawValue>,
    /// To find the view that a patch URL belongs to.
    pub routes: Arc<Shared>,
    pub inbox: mpsc::Receiver<Request>,
    /// Encoded frames for the client.
    pub outbox: mpsc::Sender<String>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ViewFailure {
    #[error("{0}")]
    View(ViewError),
    #[error(transparent)]
    Event(#[from] EventError),
    #[error("panicked: {0}")]
    Panic(String),
    #[error("push_event {name:?} has a payload that is not valid JSON: {source}")]
    PushEventPayload {
        name: String,
        source: serde_json::Error,
    },
    #[error("mount returned push_event {name:?}, which only handlers can use")]
    PushEventInMount { name: String },
    #[error("mount returned {navigation:?}; return Mounted::Redirect to leave the page")]
    NavigationInMount { navigation: Navigation },
    #[error(transparent)]
    Params(#[from] ParamsError),
    #[error("the token's session does not decode: {0}")]
    Session(serde_json::Error),
    #[error("cannot patch to {url:?}: no route of this view serves it")]
    PatchTarget { url: String },
    #[error("handle_params patched {MAX_PATCHES} times in a row, the last to {url:?}")]
    PatchLoop { url: String },
    #[error("could not encode a message for the client: {0}")]
    Encode(#[from] serde_json::Error),
}

/// Runs `future`, turning a panic inside it into a failure.
pub(crate) async fn guarded<T>(
    future: impl Future<Output = Result<T, ViewFailure>>,
) -> Result<T, ViewFailure> {
    AssertUnwindSafe(future)
        .catch_unwind()
        .await
        .unwrap_or_else(|panic| Err(ViewFailure::Panic(panic_message(panic.as_ref()))))
}

fn panic_message(panic: &(dyn Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|message| (*message).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with a non-text payload".to_owned())
}

/// What mounting a view produced.
pub(crate) enum Opened<V: LiveView> {
    View {
        update: Update<V>,
        rendered: Rendered,
    },
    Redirect(String),
}

/// Mounts a view at `location` and renders it, rejecting effects that mount cannot have.
pub(crate) async fn mount<V: LiveView>(
    app: &V::App,
    location: &Location,
    session: &RawValue,
) -> Result<Opened<V>, ViewFailure> {
    let params = location.decode::<V::Params>()?;
    let session = serde_json::from_str(session.get()).map_err(ViewFailure::Session)?;
    let span = tracing::info_span!("mount", view = std::any::type_name::<V>());
    guarded(
        async {
            let mounted = V::mount(Mount::new(app, params, session))
                .await
                .map_err(ViewFailure::View)?;
            let update = match mounted {
                Mounted::View(update) => update,
                Mounted::Redirect(to) => return Ok(Opened::Redirect(to)),
            };
            for effect in &update.effects {
                match effect {
                    Effect::PushEvent { name, .. } => {
                        return Err(ViewFailure::PushEventInMount { name: name.clone() });
                    }
                    Effect::Navigate(navigation) => {
                        return Err(ViewFailure::NavigationInMount {
                            navigation: navigation.clone(),
                        });
                    }
                    Effect::Start { .. } | Effect::Cancel(_) | Effect::Title(_) => {}
                }
            }
            let rendered = tracing::debug_span!("render").in_scope(|| update.state.render());
            Ok(Opened::View { update, rendered })
        }
        .instrument(span),
    )
    .await
}

/// The last title that `effects` set, for a page rendered over HTTP.
pub(crate) fn title<I>(effects: &[Effect<I>]) -> Option<&str> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Title(title) => Some(title.as_str()),
        _ => None,
    })
}

/// Runs a view until the client leaves, the socket closes or the view fails.
pub(crate) async fn run<V: LiveView>(app: V::App, channels: Channels) {
    let view = std::any::type_name::<V>();
    let Channels {
        join,
        location,
        session,
        routes,
        mut inbox,
        outbox,
    } = channels;
    let (info_sender, mut info_inbox) = mpsc::channel(INFO_CAPACITY);
    let mut effects = Effects::new(info_sender);

    let joined = mount::<V>(&app, &location, &session)
        .await
        .and_then(|opened| match opened {
            Opened::View { update, rendered } => {
                let applied = effects.apply(update.effects)?;
                let response = JoinResponse {
                    rendered: applied.changes(Some(diff::full(&rendered))),
                    liveview_version: client::LIVEVIEW_VERSION,
                };
                let reply = protocol::encode_reply(&join, Status::Ok, response)?;
                Ok((Some((update.state, rendered)), reply))
            }
            // The client leaves the page, so there is no view to keep.
            Opened::Redirect(to) => {
                let reply = protocol::encode_reply(&join, Status::Error, Move::redirect(&to))?;
                Ok((None, reply))
            }
        });
    let (mut state, mut rendered) = match joined {
        Ok((view_state, reply)) => {
            if outbox.send(reply).await.is_err() {
                return;
            }
            match view_state {
                Some(view_state) => view_state,
                None => return,
            }
        }
        Err(failure) => {
            tracing::error!(view, %failure, "mount failed");
            let response = ErrorResponse {
                reason: join_error_reason(&failure),
            };
            if let Ok(reply) = protocol::encode_reply(&join, Status::Error, response) {
                // The socket may already be gone, and the failure is logged either way.
                let _ = outbox.send(reply).await;
            }
            return;
        }
    };

    loop {
        let (message, label) = tokio::select! {
            request = inbox.recv() => match request {
                Some(Request::Event { reply_to, payload }) => {
                    let label = format!("event {:?}", payload.event);
                    (Message::Event { reply_to, payload }, label)
                }
                Some(Request::Patch { reply_to, location }) => {
                    (Message::Patch { reply_to, location }, "patch".to_owned())
                }
                Some(Request::Leave { reply_to }) => {
                    if let Ok(reply) = protocol::encode_reply(&reply_to, Status::Ok, EmptyResponse {}) {
                        // Leaving ends the view whether or not the reply arrives.
                        let _ = outbox.send(reply).await;
                    }
                    return;
                }
                // The socket task has stopped.
                None => return,
            },
            Some((run, info)) = info_inbox.recv() => {
                if !effects.is_current(run) {
                    continue;
                }
                (Message::Info(info), "info".to_owned())
            }
            Some(finished) = effects.tasks.join_next() => match effect_failure(finished) {
                None => continue,
                Some(failure) => {
                    fail(view, "effect", &failure, &join, &outbox).await;
                    return;
                }
            },
        };

        let result = settle(state, message, &app, &routes, &mut effects)
            .await
            .and_then(|settled| {
                let diff_span = tracing::debug_span!("diff", bytes = tracing::field::Empty);
                let frames = diff_span.in_scope(|| {
                    encode_changes(
                        &join,
                        settled.reply_to.as_ref(),
                        &settled.applied,
                        diff::diff(&rendered, &settled.rendered),
                    )
                })?;
                diff_span.record("bytes", frames.iter().map(String::len).sum::<usize>());
                Ok((settled.state, settled.rendered, frames))
            });
        match result {
            Ok((next_state, next_rendered, frames)) => {
                state = next_state;
                rendered = next_rendered;
                for frame in frames {
                    if outbox.send(frame).await.is_err() {
                        return;
                    }
                }
            }
            Err(failure) => {
                fail(view, &label, &failure, &join, &outbox).await;
                return;
            }
        }
    }
}

/// The reason to give a client whose join failed, which decides what it does next.
fn join_error_reason(failure: &ViewFailure) -> &'static str {
    match failure {
        // The URL or the token no longer fit this version of the view, and a page load
        // gives the client new ones.
        ViewFailure::Params(_) | ViewFailure::Session(_) => "stale",
        _ => "join crashed",
    }
}

enum Message<I> {
    Event {
        reply_to: ReplyTo,
        payload: EventPayload,
    },
    Patch {
        reply_to: ReplyTo,
        location: Location,
    },
    Info(I),
}

/// The state after a message and everything it led to, ready to send.
struct Settled<V: LiveView> {
    state: V,
    rendered: Rendered,
    reply_to: Option<ReplyTo>,
    applied: Applied,
}

/// Runs one handler, then `handle_params` for each patch it asks for, and renders the result.
async fn settle<V: LiveView>(
    state: V,
    message: Message<V::Info>,
    app: &V::App,
    routes: &Shared,
    effects: &mut Effects<V::Info>,
) -> Result<Settled<V>, ViewFailure> {
    guarded(async {
        let (update, reply_to) = match message {
            Message::Event { reply_to, payload } => {
                let event = V::Event::decode(&payload.event, payload.value.as_value())?;
                let span = tracing::info_span!("handle_event", event = payload.event);
                let update = state.handle_event(event, app).instrument(span).await;
                (update.map_err(ViewFailure::View)?, Some(reply_to))
            }
            Message::Patch { reply_to, location } => {
                let params = location.decode::<V::Params>()?;
                let span = tracing::info_span!("handle_params");
                let update = state.handle_params(params, app).instrument(span).await;
                (update.map_err(ViewFailure::View)?, Some(reply_to))
            }
            Message::Info(info) => {
                let span = tracing::info_span!("handle_info");
                let update = state.handle_info(info, app).instrument(span).await;
                (update.map_err(ViewFailure::View)?, None)
            }
        };
        let mut state = update.state;
        let mut applied = effects.apply(update.effects)?;
        let mut patches = 0;
        // The last URL patched to, which the client must show if nothing else moves it.
        let mut patched = None;
        // Only a patch is followed here; a navigation or redirect stays for the client.
        while matches!(applied.navigation, Some(Navigation::Patch(_))) {
            let Some(Navigation::Patch(url)) = applied.navigation.take() else {
                break;
            };
            patches += 1;
            if patches > MAX_PATCHES {
                return Err(ViewFailure::PatchLoop { url });
            }
            let location = match routes.find(&url) {
                Some((route, location)) if route.view == std::any::type_name::<V>() => location,
                _ => return Err(ViewFailure::PatchTarget { url }),
            };
            let params = location.decode::<V::Params>()?;
            let update = state
                .handle_params(params, app)
                .await
                .map_err(ViewFailure::View)?;
            state = update.state;
            applied = applied.then(effects.apply(update.effects)?);
            patched = Some(url);
        }
        applied.navigation = applied.navigation.or(patched.map(Navigation::Patch));
        let rendered = tracing::debug_span!("render").in_scope(|| state.render());
        Ok(Settled {
            state,
            rendered,
            reply_to,
            applied,
        })
    })
    .await
}

/// Encodes the reply to an event, or pushes if no event asked and something changed.
fn encode_changes(
    join: &ReplyTo,
    reply_to: Option<&ReplyTo>,
    applied: &Applied,
    diff: Option<Diff<'_>>,
) -> Result<Vec<String>, serde_json::Error> {
    let changes = applied.changes(diff);
    let movement = applied.movement();
    match reply_to {
        Some(reply_to) => {
            let response = EventResponse {
                diff: (!changes.is_empty()).then_some(changes),
                movement,
            };
            Ok(vec![protocol::encode_reply(
                reply_to,
                Status::Ok,
                response,
            )?])
        }
        None => {
            let mut frames = Vec::new();
            if !changes.is_empty() {
                frames.push(protocol::encode_push(
                    join.join_ref.as_deref(),
                    &join.topic,
                    "diff",
                    changes,
                )?);
            }
            if let Some(movement) = movement {
                frames.push(protocol::encode_move_push(
                    join.join_ref.as_deref(),
                    &join.topic,
                    movement,
                )?);
            }
            Ok(frames)
        }
    }
}

/// Logs a failure and tells the client, which then joins again.
async fn fail(
    view: &str,
    during: &str,
    failure: &ViewFailure,
    join: &ReplyTo,
    outbox: &mpsc::Sender<String>,
) {
    tracing::error!(view, during, %failure, "view failed");
    match protocol::encode_push(
        join.join_ref.as_deref(),
        &join.topic,
        "phx_error",
        EmptyResponse {},
    ) {
        // The socket may already be gone, and the failure is logged either way.
        Ok(frame) => drop(outbox.send(frame).await),
        Err(error) => tracing::error!(view, %error, "could not encode phx_error"),
    }
}

fn effect_failure(finished: Result<(), JoinError>) -> Option<ViewFailure> {
    match finished {
        Err(error) if error.is_panic() => Some(ViewFailure::Panic(panic_message(
            error.into_panic().as_ref(),
        ))),
        // Effects are cancelled on purpose when they are replaced.
        Ok(()) | Err(_) => None,
    }
}

/// One run of a named effect. Messages from earlier runs are dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    name: &'static str,
    id: u64,
}

/// The title, events and navigation an update adds to the page.
struct Applied {
    title: Option<String>,
    events: Vec<(String, Value)>,
    navigation: Option<Navigation>,
}

impl Applied {
    /// Combines with what `handle_params` added after a patch. Later values win.
    fn then(self, later: Self) -> Self {
        Self {
            title: later.title.or(self.title),
            events: [self.events, later.events].concat(),
            navigation: later.navigation,
        }
    }

    fn movement(&self) -> Option<Move<'_>> {
        self.navigation.as_ref().map(|navigation| match navigation {
            Navigation::Patch(url) => Move::patch(url),
            Navigation::Navigate(url) => Move::navigate(url),
            Navigation::Redirect(url) => Move::redirect(url),
        })
    }

    fn changes<'a>(&'a self, diff: Option<Diff<'a>>) -> Changes<'a> {
        Changes {
            diff,
            title: self.title.as_deref(),
            events: &self.events,
        }
    }
}

/// The running effects of a view. Dropping it aborts them all.
struct Effects<I> {
    sender: mpsc::Sender<(Option<Run>, I)>,
    tasks: JoinSet<()>,
    named: HashMap<&'static str, (u64, AbortHandle)>,
    next_id: u64,
}

impl<I: Send + 'static> Effects<I> {
    fn new(sender: mpsc::Sender<(Option<Run>, I)>) -> Self {
        Self {
            sender,
            tasks: JoinSet::new(),
            named: HashMap::new(),
            next_id: 0,
        }
    }

    fn is_current(&self, run: Option<Run>) -> bool {
        run.is_none_or(|run| {
            self.named
                .get(run.name)
                .is_some_and(|(id, _)| *id == run.id)
        })
    }

    fn apply(&mut self, effects: Vec<Effect<I>>) -> Result<Applied, ViewFailure> {
        let mut applied = Applied {
            title: None,
            events: Vec::new(),
            navigation: None,
        };
        for effect in effects {
            match effect {
                Effect::Start { name, work } => self.start(name, work),
                Effect::Cancel(name) => self.cancel(name),
                Effect::Title(title) => applied.title = Some(title),
                Effect::Navigate(navigation) => applied.navigation = Some(navigation),
                Effect::PushEvent { name, payload } => match payload {
                    Ok(payload) => applied.events.push((name, payload)),
                    Err(source) => return Err(ViewFailure::PushEventPayload { name, source }),
                },
            }
        }
        Ok(applied)
    }

    fn start(&mut self, name: Option<&'static str>, work: Work<I>) {
        let run = name.map(|name| {
            self.cancel(name);
            self.next_id += 1;
            Run {
                name,
                id: self.next_id,
            }
        });
        let handle = self.tasks.spawn(perform(work, run, self.sender.clone()));
        if let Some(run) = run {
            self.named.insert(run.name, (run.id, handle));
        }
    }

    fn cancel(&mut self, name: &'static str) {
        if let Some((_, handle)) = self.named.remove(name) {
            handle.abort();
        }
    }
}

/// Does the work of one effect, stopping early if the view has ended.
async fn perform<I>(work: Work<I>, run: Option<Run>, sender: mpsc::Sender<(Option<Run>, I)>) {
    // A failed send means the view has ended, so the work is no longer needed.
    match work {
        Work::Task(future) => drop(sender.send((run, future.await)).await),
        Work::Every { period, message } => {
            let mut interval = time::interval_at(Instant::now() + period, period);
            interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
            loop {
                interval.tick().await;
                if sender.send((run, message())).await.is_err() {
                    return;
                }
            }
        }
        Work::Subscribe(mut stream) => {
            while let Some(item) = stream.next().await {
                if sender.send((run, item)).await.is_err() {
                    return;
                }
            }
        }
    }
}
