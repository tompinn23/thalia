# lv specification

`lv` is a server-driven UI library for axum, modelled on Phoenix LiveView. Page state lives in a Rust value on the server. The browser sends events over a WebSocket, the server computes new state, and only the changed parts of the HTML go back.

This file says what `lv` is and how it behaves. The build order is in [plan.md](plan.md). The plan also shows which parts exist.

## What using it looks like

```rust
use std::time::Duration;
use lv::{Event, LiveRoutes, LiveView, Mount, Mounted, Rendered, Update, ViewResult, html};

struct Counter {
    count: i64,
}

#[derive(Event)]
enum CounterEvent {
    Add { by: i64 },
    Reset,
}

enum CounterInfo {
    Tick,
}

#[derive(serde::Deserialize)]
struct CounterParams {
    start: i64,
}

impl LiveView for Counter {
    type App = ();
    type Session = ();
    type Params = CounterParams;
    type Event = CounterEvent;
    type Info = CounterInfo;

    async fn mount(cx: Mount<'_, Self>) -> ViewResult<Mounted<Self>> {
        let state = Self { count: cx.params.start };
        Ok(Update::new(state)
            .every(Duration::from_secs(1), || CounterInfo::Tick)
            .into())
    }

    async fn handle_event(self, event: CounterEvent, _app: &()) -> ViewResult<Update<Self>> {
        let count = match event {
            CounterEvent::Add { by } => self.count + by,
            CounterEvent::Reset => 0,
        };
        Ok(Update::new(Self { count }))
    }

    async fn handle_info(self, info: CounterInfo, _app: &()) -> ViewResult<Update<Self>> {
        match info {
            CounterInfo::Tick => Ok(Update::new(Self { count: self.count + 1 })),
        }
    }

    fn render(&self) -> Rendered {
        html! {
            <main id="counter">
                <p id="count">"Count is " {self.count}</p>
                <button id="add" phx-click={CounterEvent::Add { by: 1 }}>"+1"</button>
                <button id="reset" phx-click={CounterEvent::Reset}>"Reset"</button>
            </main>
        }
    }
}

// In main: an ordinary axum router, merged with any other routes. `config` is a `Config`.
let app: axum::Router = LiveRoutes::new(config, ())
    .layout(root)
    .live::<Counter>("/counter/{start}")
    .into_router();
```

Clicking "+1" sends one small event and receives a diff shaped like `{"0":"6"}`. No application JavaScript is needed.

## Scope

**v0.1:** server-rendered first paint, live updates, typed events, forms, keyed lists, background messages, URL patching, live navigation, signed sessions, crash recovery.

**After v0.1:** streams, stateful components, a builder for client-side JS commands, uploads, flash messages, nested views. The design must leave room for these, but v0.1 has no code for them.

**Not planned:** a WASM client, offline use, long-polling, clustering, Elixir interoperability.

## Main decisions

| # | Decision | Why | Cost |
|---|---|---|---|
| D1 | Use the official `phoenix` and `phoenix_live_view` JS clients, unmodified | DOM patching, focus handling, form recovery, debounce and navigation are already solved there. [PyView](https://github.com/ogrodnek/pyview) and [LiveViewJS](https://deno.land/x/liveviewjs@0.4.3) take the same route. | The wire protocol is internal to Phoenix and can change in any release. Versions are pinned exactly. |
| D2 | Find changes by comparing the new render with the previous one | Views stay plain structs, and a missed dependency cannot leave the page stale. | Every render evaluates the whole template, and each connection keeps its last render in memory. |
| D3 | Handlers take `self` and return the next state plus effects | Handlers return a new value instead of mutating, and an error can never leave half-updated state behind. | Slightly more verbose than `&mut self`. In the todo example, struct update syntax kept handlers short. |
| D4 | Our own template macros: `html!` for inline markup, parsed with `rstml`, and `html_file!` for files | Diffs need static and dynamic parts kept separate. Maud and Askama produce finished strings. | We own the macros and a small HTML parser for files. |
| D5 | One tokio task per live view | Events run in order without locks, and a failure is confined to one view. | Needs `panic = "unwind"`. |

D1 is the decision everything else rests on. The alternative is a client of our own, which frees us from Phoenix's protocol but means rebuilding thousands of lines of browser code. The closest existing Rust option, [`dioxus-liveview`](https://docs.rs/crate/dioxus-liveview/0.7.7), has its own protocol and component model.

## Programming model

### The trait

```rust
pub trait LiveView: Sized + Send + Sync + 'static {
    type App: Clone + Send + Sync + 'static;
    type Session: Serialize + DeserializeOwned + Send;
    type Params: DeserializeOwned + Send;
    type Event: Event;
    type Info: Send + 'static;

    fn mount(cx: Mount<'_, Self>) -> impl Future<Output = ViewResult<Mounted<Self>>> + Send;
    fn handle_event(self, event: Self::Event, app: &Self::App) -> impl Future<Output = ViewResult<Update<Self>>> + Send;
    fn handle_info(self, info: Self::Info, app: &Self::App) -> impl Future<Output = ViewResult<Update<Self>>> + Send;
    fn handle_params(self, params: Self::Params, app: &Self::App) -> impl Future<Output = ViewResult<Update<Self>>> + Send;
    fn render(&self) -> Rendered;
}
```

- `App` holds shared dependencies such as a database pool.
- `Session` is per-user data captured during the HTTP request. See [Security](#security). Every view in one `LiveRoutes` has the same `Session`. `LiveRoutes::new(config, app)` is for views whose session is `()`, and `LiveRoutes::with_session(config, app, fn(&Parts) -> Session)` builds it from the request.
- `Event` is `std::convert::Infallible` for a view with no events.
- `Params` is deserialized from path and query parameters together. Path parameters win on a name clash.
- `Info` carries messages from the server side: timers, finished tasks, subscriptions. A view with none uses `std::convert::Infallible`.
- `handle_params` runs when the URL changes within the same view, not after `mount`. Its default implementation returns an error naming the view.
- `ViewResult<T>` is `Result<T, ViewError>`. `ViewError` wraps any `Error + Send + Sync`, so `?` works.

### Lifecycle

1. **HTTP request.** `mount` then `render` produce a complete page. The state is then dropped.
2. **WebSocket join.** `mount` runs again in a new task, and the full render is sent as statics and dynamics.
3. **Loop.** Each event, info message or URL change runs one handler, then `render`, then the diff.
4. **End.** The task stops when the client leaves, the socket closes, or a handler fails. Its background work is aborted.

`mount` therefore runs twice per page load and must not have side effects such as inserting a row.

`Mounted` is either `View(Update<V>)` or `Redirect(String)`. A redirect becomes an HTTP 302 in step 1 and a join error `{"redirect":{"to":…}}` in step 2, so the client does a full page load either way. `Mount` carries `app`, the decoded `params` and the `session`. Parameters that do not decode give HTTP 400.

### Effects

Effects are values attached to an `Update`. The runtime runs them after the handler returns.

| Method | Effect |
|---|---|
| `.task(future)` | Run a future and deliver its output to `handle_info` |
| `.every(duration, fn)` | Deliver a message on an interval |
| `.subscribe(stream)` | Deliver every stream item, for example from a `tokio::sync::broadcast` channel |
| `.task_as(name, …)`, `.every_as(name, …)`, `.subscribe_as(name, …)` | The same, replacing whatever runs under that name |
| `.cancel(name)` | Stop the effect with that name, if it is running |
| `.title(text)` | Set the page title |
| `.push_event(name, payload)` | Send an event to a client hook |
| `.patch(url)` | Change the URL and stay in this view. The server runs `handle_params` itself, at most 8 times in a row |
| `.navigate(url)` | Switch to another live view over the same socket |
| `.redirect(url)` | Do a full page load |

If an update has more than one of the last three, the last one wins. `patch_link` and `navigate_link` render the matching `<a>` for use in templates; a patch link to a URL that another view serves becomes a navigation.

The HTTP render applies `.title` only. Tasks, timers and subscriptions start on the connected mount, so views need no "am I connected?" check. `.cancel` has nothing to stop there. Any other effect returned from `mount` is an error.

**Named effects** are for work that a newer request makes obsolete, such as a search per keystroke or a subscription to the item in the URL:

```rust
SearchEvent::Search(form) => {
    let results = search::run(app.clone(), form.query.clone());
    Ok(Update::new(Self { form, loading: true, ..self })
        .task_as("search", async move { SearchInfo::Found(results.await) }))
}
```

Names are `&'static str` and are shared by all three kinds of effect within a view. Once an effect is replaced or cancelled, none of its messages reach `handle_info`, including any already waiting in the inbox. Cancelling drops the future at its next `.await` and does not undo work already done, so writes that must finish do not belong in a named task.

**Slow work belongs in `.task`.** A view handles one message at a time, so a handler that awaits for two seconds freezes its page for two seconds. Other views are unaffected. The client gives up on an event after 30 seconds and reloads the page. Quick queries are fine in a handler. For anything slower, set a loading flag, start a task and finish in `handle_info`.

### Events

`#[derive(Event)]` maps an enum to event names and payloads. Variant names become snake_case.

- **Payload events.** `phx-click={CounterEvent::Add { by: 1 }}` renders the client's JS push command, `[["push",{"event":"add","value":{"by":1}}]]`. Values keep their JSON types.
- **Form events.** A variant marked `#[event(form)]`, such as `Save(TodoForm)`, gets its payload from the form. The derive adds a constant holding its name, so templates write `phx-submit={TodoEvent::SAVE}`.

A variant with unnamed fields must be one of these two kinds; payload events use named fields or none.

Form bodies arrive URL-encoded and are deserialized into the variant's type with `serde_html_form`. A repeated field, such as a group of checkboxes, fills a `Vec`. Bracketed names such as `todo[title]` are not supported; nested events cover the same need. Extra fields are ignored, including the `_unused_*` markers the client adds for untouched inputs. Form fields should be strings where the user can type something invalid: validation belongs in the handler, while a decode failure is an error.

In templates, event attributes such as `phx-click` and `phx-submit` accept only typed events. A string literal there is a compile error.

### Splitting up a large view

A feature within a view, such as a comment section, can keep its state, events and markup in its own module. It is a plain struct, not a `LiveView`:

```rust
// comments.rs
impl Comments {
    pub async fn handle_event(self, event: CommentEvent, app: &App) -> ViewResult<Self> { … }
    pub fn render(&self) -> Rendered { … }
}
```

The view nests the feature's events in its own enum and passes them on:

```rust
#[derive(Event)]
enum ShowEvent {
    Close,
    #[event(nested)]
    Comments(CommentEvent),
}

// in handle_event
ShowEvent::Comments(event) => {
    let comments = self.comments.handle_event(event, app).await?;
    Ok(Update::new(Self { comments, ..self }))
}

// in render
html! { <section id="comments">{ShowEvent::COMMENTS.scope(self.comments.render())}</section> }
```

On the wire, the nested `add` event is called `comments.add`. `scope` returns the markup with that prefix on every event in it, so the feature does not know where it is used, and scopes can be nested. Leaving out `scope` makes the feature's events fail to decode. Markup passed into a feature from its parent must not go through the feature's scope.

Features return state only, so the view attaches any effects. Each feature is one field in the view. A widget repeated per row, with its own state, must be keyed by hand in v0.1; stateful components are meant for that case.

## Templates

`html!` returns a `Rendered`:

```rust
pub struct Rendered {
    statics: &'static [&'static str], // always dynamics.len() + 1
    dynamics: Vec<Dynamic>,
    root: bool, // exactly one root element
}

enum Dynamic {
    Text(String), // already escaped
    Event(EventAttr), // kept structured so that scope can prefix its name
    Nested(Rendered),
    Keyed(Vec<(Key, Rendered)>),
}
```

Rules:

- Text must be quoted: `"Count is " {self.count}`. An `rstml` trial on stable Rust lost whitespace in unquoted text, turning `Count is {n}, ok?` into `Count is` and `, ok ?`.
- `{expr}` accepts text-like values, numbers, `Rendered`, and `Option` of these.
- Conditionals are Rust expressions whose branches each call `html!`.
- Lists use `keyed(items, key_fn, row_fn)`. Duplicate keys panic, which ends the view like any other failure.
- Reusable markup is a plain function that returns `Rendered`.
- `bool` and `Option` attribute values add or omit the attribute. A dynamic attribute is therefore sent whole, name included, when it changes.
- Comments are dropped. Doctypes are only supported in template files.
- All dynamic values are HTML-escaped. `raw(html)` is the only bypass.
- Dynamic content inside `<script>` or `<style>` is a compile error, as are dynamic tag and attribute names.

### Template files

`html_file!("layouts/app.html")` compiles a file into the same `Rendered` as `html!`. Any template can live in a file; layouts are the main use.

- The path is relative to the crate's `Cargo.toml`. The file is compiled in, so it is not needed at runtime, and editing it triggers a rebuild.
- Text is ordinary HTML and is not quoted. `{expr}` holds a Rust expression that can use any variable in scope where the macro is called.
- `<script>` and `<style>` contents are copied as they are, so braces there are literal. They are also literal inside quoted attribute values. In text, a literal brace is written `{"{"}`.
- Every element needs a closing tag or `/>`, apart from void elements such as `<br>`. Whitespace at the start and end of the file is ignored.
- Value, attribute and escaping rules are the same as for `html!`.
- Markup errors name the file and line. Type errors inside `{expr}` name the problem, such as an unknown field, but point at the `html_file!` call, because stable Rust cannot point into another file.

## Layouts

A layout is a function with typed arguments whose markup is usually a file. There are two kinds.

**The root layout** is the HTML document around the view. It is set once per `LiveRoutes`, rendered on each HTTP page load, and never diffed.

```rust
fn root(page: Page<'_, Session>) -> Rendered {
    html_file!("layouts/root.html")
}

LiveRoutes::new(config, app_state).layout(root)
```

```html
<!DOCTYPE html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <title>{page.title.unwrap_or("My app")}</title>
    <link rel="stylesheet" href="/app.css">
    {page.scripts}
  </head>
  <body>{page.content}</body>
</html>
```

`page.scripts` holds the client script tags and `page.content` the view's container. Without `.layout`, a plain document with the title and scripts is used. `page.session` is the captured session, so all views in one `LiveRoutes` share a `Session` type.

**An app layout** is shared UI inside the view, such as navigation. Views call it from `render`, so it updates live, and its unchanged parts add nothing to a diff.

```rust
fn app_layout(user: &User, active: Tab, content: Rendered) -> Rendered {
    html_file!("layouts/app.html")
}
```

```html
<nav id="nav">
  <a href="/todos" class={tab_class(active, Tab::Todos)}>Todos</a>
  <span id="user">{&user.name}</span>
</nav>
<main id="content">{content}</main>
```

Live navigation replaces the app layout along with the view but leaves the root layout in place. Anything in the root layout other than the title therefore stays as it was until a full page load, so an active-tab highlight belongs in the app layout. Pages that need a different root layout go in a separate `LiveRoutes`.

## Diffing

`diff(old, new)` is a pure function that returns the wire value, or nothing if the renders match.

| Case | Output |
|---|---|
| Same statics | Only the dynamics that changed, by index |
| Different statics | The whole subtree, including statics |
| Changed text or event | The new string |
| Row unchanged, same index | Nothing |
| Row changed, same index | Row diff |
| Row moved | Old index, or `[old index, row diff]` |
| New row | The full row |
| List was empty | The full list, including statics |
| List is now empty | `{"k":{"kc":0}}` |

Statics are compared by content, with pointer equality as a fast path, so no fingerprints are needed.

Phoenix requires every row of a list to share one template. Rust closures can return different templates from different branches, so `lv` wraps each row: the list's statics are always `["",""]` and the row is nested at index 0. Row statics are sent once in the shared template table `p`. `tests/differential.rs` checks this encoding against the client's own renderer.

### Cost

`cargo bench` measures a table with seven dynamic values per row. On a desktop PC:

| | 10 rows | 1,000 rows |
|---|---|---|
| Render | 7 µs | 0.9 ms |
| Find and encode one changed row | 1 µs | 0.08 ms |
| Sent for one changed row | 47 bytes | 51 bytes |
| Memory kept per connection | 5 KB | 547 KB |

Time is not a concern at these sizes, so comparing renders (D2) stays. An idle connection to the counter example costs about 146 KiB of resident memory in the server (1,000 connections, debug build, Windows; `tests/load.rs`). Memory is the limit for long lists: 1,000 connections showing 1,000 rows each would keep about 550 MB. Long lists should be paginated until streams exist.

## Wire protocol

Taken from the source of `phoenix` 1.8.17 and `phoenix_live_view` 1.2.15, the pinned versions. When this section and that source disagree, the source is right.

### Transport

The client connects to `/live/websocket?vsn=2.0.0`. Each text frame is a JSON array:

```
[join_ref, ref, topic, event, payload]
```

Replies use the event `phx_reply` with payload `{"status":"ok"|"error","response":{...}}` and echo `join_ref` and `ref`. Server pushes have a null `ref`. Binary frames are used only for uploads, so v0.1 rejects them.

### Client to server

| Topic | Event | Payload | Successful response |
|---|---|---|---|
| `phoenix` | `heartbeat` | `{}` | `{}` |
| `lv:<id>` | `phx_join` | `url` or `redirect`, `params`, `session`, `static` | `{"rendered":…,"liveview_version":"1.2.15"}` |
| `lv:<id>` | `event` | `type`, `event`, `value`, optional `meta`, `cid` | `{"diff":…}` or `{}` |
| `lv:<id>` | `live_patch` | `url` | `{"diff":…}`, `{}`, or `{"link_redirect":true}` if another view owns the URL |
| `lv:<id>` | `phx_leave` | `{}` | `{}` |

For `type: "form"`, `value` is a URL-encoded string and `meta._target` names the changed input. For other types, `value` is JSON.

An event reply can also carry `redirect` or `live_redirect` in place of a diff.

### Server to client

| Event | Payload |
|---|---|
| `diff` | A diff that no client event asked for |
| `live_patch`, `live_redirect` | `{"to":…,"kind":"push"\|"replace"}` |
| `redirect` | `{"to":…}` |
| `phx_error` | `{}`; the view crashed and the client will rejoin |

### Join errors

| Response | Client behaviour |
|---|---|
| `{"reason":"stale"}` or `{"reason":"unauthorized"}` | Loads the page over HTTP |
| `{"redirect":{…}}` or `{"live_redirect":{…}}` | Follows it |
| Anything else | Shows the error state and reloads after a random delay |

### Diff keys

| Key | Meaning |
|---|---|
| `"0"`, `"1"`, … | Dynamic at that index: a string or a nested object |
| `s` | Statics: an array, or an index into `p` |
| `p` | Shared statics for this message, as an array |
| `r` | On a nested template, `1` if it has a single root element. At the top level, a hook reply, so `lv` never marks the outermost template |
| `k`, `kc`, `km` | List entries, entry count, and whether any entry moved |
| `t` | Page title |
| `e` | Pushed events, as `[name, payload]` pairs |
| `c`, `stream` | Components and streams, unused in v0.1 |

### Page markup

The view's container needs an `id` starting with `phx-`, plus `data-phx-main`, `data-phx-session` and `data-phx-static`. The join topic is `lv:` followed by that `id`. `data-phx-static` stays empty in v0.1.

## Runtime

```
browser ── WebSocket ── socket task ──┬── view task (state, last render, effects)
                                      └── view task
```

- The socket task decodes frames, answers heartbeats, handles joins and routes messages by topic. It knows nothing about view types.
- A view task owns its state and last render, and handles one message at a time.
- Messages from named effects carry the id of the run that sent them. The view task drops any whose run is no longer current.
- Inboxes and the outgoing queue are bounded. A full inbox ends that view with a logged error. A full outgoing queue makes views wait.
- `LiveRoutes` keeps its own table from path to view, because a join carries a URL and axum's router cannot be asked which view type matches it. `into_router` registers the same paths with axum, so there is one source of truth.
- The pinned client files are compiled into the crate and served with a small startup script. Applications with client hooks can bundle the same npm versions themselves.

### Failures

| Failure | Result |
|---|---|
| `mount` fails over HTTP | 500 response, error logged |
| `mount` fails on join | Error reply; the client reloads the page |
| A handler fails or panics | Logged with view and event name, then `phx_error`; the client rejoins with a fresh `mount` |
| An event does not decode | Same as a handler failure |
| A frame is malformed | Socket closed with code 1002, error logged; the client reconnects |
| The connection drops | View tasks stop; the client reconnects and mounts again |
| A join names a URL that no view serves | `stale` reply; the client loads the page over HTTP |
| An event arrives for a view that has failed | `unmatched topic` reply; the client is already joining again |

View state is lost whenever a view restarts. Anything that must survive belongs in the URL or a database. The client resubmits form contents by itself through `phx-change`.

## Security

- **Session token.** `LiveRoutes::with_session` takes a function that builds `Session` from the HTTP request. The result, the container `id` and an issue time are signed with HMAC-SHA256 and placed in the page's `data-phx-session`. The container `id` is random for each page load. Every join checks signature, `id` and age: an expired token is answered with `stale` and any other bad token with `unauthorized`, and the client loads the page over HTTP in both cases. Live navigation reuses the page's token, so it never rebuilds the session. The token is signed, **not encrypted**: users can read it, so it must not contain secrets. `Config` requires a secret of at least 32 bytes and sets the token's maximum age, a day by default.
- **Authorization.** axum middleware on a page route does not run for joins or live navigation. Views must check access in `mount`, and again in handlers for sensitive actions.
- **Navigation boundary.** Live navigation works only within one `LiveRoutes`. Anything else gets a normal page load, so middleware runs.
- **Revocation.** A token stays valid until it expires, even after logout. `mount` must check anything that can be revoked.
- **Origin.** The WebSocket upgrade is refused with 403 unless `Origin`'s host and port match one of the configured hosts, ignoring case. A handshake with no `Origin` is allowed, because browsers always send one and the attack this stops needs a browser.
- **Limits.** `Config` sets the largest WebSocket message (64 KiB), the views per socket (8) and the client messages that can wait for one view (64). An oversized message closes the socket, a join beyond the view limit is answered with `too many views`, and an event that overflows an inbox stops that view like any other failure.
- **Shutdown.** `LiveRoutes::shutdown()` returns a handle. `start()` closes every socket with code 1012 and refuses new ones with 503, so that `axum::serve(..).with_graceful_shutdown(..)` can finish and clients reconnect to the next instance.
- **Tracing.** Each mount, handler, render and diff runs in a `tracing` span (`mount`, `handle_event`, `handle_params`, `handle_info`, `render`, `diff`). The diff span records the bytes sent.

## Open questions

1. **How much boilerplate is acceptable?** Stable Rust has no defaults for associated types, so each view spells out all five. An attribute macro could fill them in, but only if it proves annoying.
