# lv implementation plan

This is the order for building what [spec.md](spec.md) describes. Each milestone ends with something that runs, and the riskiest assumptions are tested first.

| Milestone | Result | Question it answers |
|---|---|---|
| 1. Walking skeleton | A hand-built counter works in a browser | Can the official client talk to our server? |
| 2. Templates and diffs | `html!` and a tested diff engine | Are diffs always right, and cheap enough? |
| 3. View runtime | The counter and todo examples use the real API | Is the API pleasant? |
| 4. Routing and security | A multi-page app with sessions | Is it safe to expose? |
| 5. Release v0.1 | Limits, shutdown, logging, API docs | Can someone else use it? |

## Layout

```
Cargo.toml            workspace and the lv crate
src/
  lib.rs              public exports
  rendered.rs         Rendered, Dynamic, escaping, full HTML output
  diff.rs             diff(old, new)
  protocol.rs         frames and typed payloads
  view.rs             LiveView, Update, Mounted, effects
  event.rs            Event trait and payload decoding
  runtime/socket.rs   socket task
  runtime/view.rs     view task
  routes.rs           LiveRoutes and the page handler
  layout.html         root layout used when none is set
  config.rs           Config: secret, allowed hosts, token age
  session.rs          token signing and checking
  params.rs           Location: path and query parameters
  links.rs            patch_link and navigate_link
  client.rs           serves the client files
  client/             pinned JS files, their licences, startup script
macros/               lv-macros: html!, html_file! and derive(Event)
examples/             counter.rs, and todo/ with its comments feature
layouts/              root.html and app.html for the examples
tests/                template tests and the differential test
benches/              render and diff costs
e2e/                  Playwright tests, pinned npm packages, client renderer
```

Files are added when a milestone needs them.

Run the load test with `cargo test --test load -- --ignored --nocapture`. Run the browser tests with `npm test` in `e2e/`, after `npm install` and `npx playwright install chromium`. They build the example first. `cargo test --workspace` also needs Node and that `npm install`, for the differential test.

Expected dependencies: `axum` (with `ws`), `tokio`, `futures-util`, `serde`, `serde_json`, `serde_html_form`, `matchit`, `hmac`, `sha2`, `base64`, `thiserror` and `tracing`. The macro crate adds `rstml`, `syn`, `quote` and `proc-macro2`.

## Milestone 1: walking skeleton

Only enough code to prove the protocol. The counter is hard-coded, with no macro, trait or signing, and the server listens on localhost only.

- [x] Turn the package into a library with a `counter` example.
- [x] Add the pinned client files with their MIT licences, and serve them.
- [x] Encode and decode frames with typed payloads.
- [x] Serve the first page with the container markup.
- [x] Handle `phx_join`, `heartbeat`, `event` and `phx_leave`.
- [x] Set up Playwright, selecting elements by `id`.

**Done when** a browser test loads the page, clicks the button, sees the count change without a page load, and finds no console errors or version warning. After a server restart, the page must reconnect by itself.

**If this fails,** revisit decision D1 before going further.

## Milestone 2: templates and diffs

- [x] `Rendered`, escaping and full HTML output.
- [x] `html!`: elements, attributes, quoted text, blocks, nested templates, void elements.
- [x] `html_file!`: an HTML parser with `{expr}` support that feeds the same code generation as `html!`.
- [x] Root and app layouts for the examples, as files.
- [x] Clear compile errors for unquoted text in `html!`, unclosed tags and dynamic `<script>` content, with file and line for `html_file!`.
- [x] `keyed` lists, including duplicate-key errors.
- [x] `diff` for every case in the spec's table.
- [x] A differential test against the real client renderer.
- [x] A benchmark for a small page and a 1,000-row table.

The differential test is the most valuable one in the project. It generates random pairs of renders `a` and `b`, gives the client's own `Rendered` class `a` followed by `diff(a, b)`, and checks that the merged tree produces the same HTML as rendering `b` directly. Two details matter:

- The client replaces unchanged elements with empty `data-phx-skip` placeholders. Clear `magicId` and `newRender` from the merged tree before the final render, and ignore `data-phx-id` when comparing.
- Call `toString` after every merge, as the browser does, because that is when shared templates are resolved.

**Done when** the differential test passes for 10,000 random pairs, the counter uses `html!` inside layouts loaded from files, and the benchmark shows whether comparing whole renders is affordable.

## Milestone 3: view runtime

- [x] The `LiveView` trait, `Update` and `Mounted`.
- [x] The socket task and view tasks, with bounded queues.
- [x] `derive(Event)` for payload, form and nested events.
- [x] Typed event attributes in both template macros, `scope`, and a compile error for string literals.
- [x] `.task`, `.every`, `.subscribe`, `.title` and `.push_event`, all aborted when the view ends.
- [x] Named effects and `.cancel`, dropping messages from replaced runs.
- [x] Errors and panics reported as `phx_error`.
- [x] A todo example: add, edit, reorder, delete, validate while typing, search, and sync between tabs. Comments are a separate feature module.

**Done when** browser tests show that:

- typing is not interrupted when an update arrives from another tab;
- reordering rows keeps focus in the row being edited;
- a deliberate panic in one view leaves other connections working, and the failed page recovers;
- closing a tab stops its timers and subscriptions;
- a slow search result never overwrites a newer one;
- the page stays responsive while a slow task runs;
- events from the comments feature reach it through its scope.

`LiveRoutes` exists with `.layout`, serving views without parameters or sessions. The page container has the fixed id `phx-main` until milestone 4 signs sessions.

## Milestone 4: routing and security

- [x] Typed path and query parameters in `LiveRoutes`, and the `Session` and `Params` types.
- [x] `handle_params`, `.patch`, `.navigate`, `.redirect`, and link helpers.
- [x] Session capture, signing, checking and expiry.
- [x] Origin checks on the WebSocket upgrade.
- [x] Redirects from `mount`, over both HTTP and WebSocket.
- [x] A login flow added to the todo example.

**Done when** browser tests cover links, back, forward and refresh on patched and navigated pages, and integration tests over a real WebSocket show that:

- a modified, expired or mismatched token is refused;
- a foreign origin is refused;
- navigating to a route outside the group falls back to a page load;
- a logged-out user cannot mount a protected view by joining directly.

## Milestone 5: release v0.1

- [x] Configurable limits, each tested at its boundary.
- [x] Graceful shutdown: close sockets so that clients reconnect to the next instance.
- [x] `tracing` spans for mount, handlers, render and diff size.
- [x] A load test with many idle connections, recording memory per connection.
- [x] Doc comments on every public item, with a compiling example on the main ones.
- [x] CI for formatting, clippy, tests and the browser suite.

**Done when** a small app can be built from the API docs alone.

## After v0.1

In suggested order:

1. **Streams**, for large lists that the server should not keep in memory.
2. **JS commands**: a typed builder for show, hide, toggle and class changes.
3. **Stateful components**, for repeated widgets with their own state. Check first whether nested events already cover enough. These add component ids to diffs and events, plus the two-step removal messages `cids_will_destroy` and `cids_destroyed`.
4. **Uploads**, which need binary frames and a channel per file.
5. **Flash messages and nested views.**

## Upgrading the client

The pinned client versions change only as a deliberate task:

1. Compare the client's `rendered.js`, `view.ts` and `constants.ts`, and the server's `channel.ex` and `diff.ex`, between the two versions.
2. Update the bundled files, the npm versions in `e2e/` and the reported `liveview_version` together.
3. Run the differential and browser tests.
4. Update the protocol section of the spec.
