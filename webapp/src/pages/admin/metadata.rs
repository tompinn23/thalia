//! Where metadata comes from: the providers asked about each show, season and movie, in chain
//! order. Add a Sonarr or Radarr, edit, reorder, switch off, remove, and test that one answers.
//! fanart.tv, which only supplies artwork, has its own card under them.

use std::future::Future;

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{
    Actor, AddButton, Admin, Live, PANEL_CLASS, cards, ghost, live, primary, text_button, use_actor,
};
use crate::api::ApiResult;
use crate::api::admin::{
    self, Fanart, MetadataSources, NewProvider, Provider, ProviderChanges, ProviderKind, Webhook,
};
use crate::components::{Card, Icon, Section, Size, Tag, TagKind, confirm};
use crate::flash::Flash;
use crate::form::{Field, Select, Submitted};

const KINDS: &[(&str, &str)] = &[("Sonarr", "sonarr"), ("Radarr", "radarr")];

const REMOVE_CLASS: &str = "cursor-pointer text-muted transition hover:text-danger";

#[component]
pub fn MetadataPage() -> impl IntoView {
    let page = live(None, admin::metadata_sources, |live| {
        view! { <Sources live /> }.into_any()
    });
    view! { <Admin title="Metadata">{page}</Admin> }
}

#[component]
fn Sources(live: Live<MetadataSources>) -> impl IntoView {
    let adding = RwSignal::new(false);
    let providers = Signal::derive(move || live.data.with(|s| s.providers.clone()));
    let fanart = Memo::new(move |_| live.data.with(|s| s.fanart.clone()));
    let webhook = Memo::new(move |_| live.data.with(|s| s.webhook.clone()));
    let actions = view! { <AddButton id="add-provider" text="Add provider" adding /> };
    let add = move || {
        adding
            .get()
            .then(|| view! { <AddProvider adding reload=live.reload /> })
    };
    let chain = cards(
        providers,
        |provider| provider.id,
        move |id, provider| {
            view! { <ProviderCard id provider providers reload=live.reload /> }.into_any()
        },
    );
    view! {
        <Section id="metadata" title="Metadata" actions=actions.into_any()>
            {add}
            {chain}
            <FanartCard fanart reload=live.reload />
            {move || webhook_card(webhook.get())}
        </Section>
    }
}

/// What to put in Sonarr's and Radarr's webhook settings.
fn webhook_card(webhook: Webhook) -> impl IntoView {
    let rows = [
        ("webhook-url", "URL", webhook.url),
        ("webhook-username", "Username", webhook.username),
        ("webhook-password", "Password", webhook.password),
    ]
    .map(|(id, label, value)| {
        view! {
            <dt class="text-muted">{label}</dt>
            <dd id=id class="select-all break-all font-mono">
                {value}
            </dd>
        }
    })
    .collect_view();
    view! {
        <Card id="webhook-card">
            <h3 class="mb-4 text-lg font-semibold">"Sonarr and Radarr webhook"</h3>
            <dl class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">{rows}</dl>
        </Card>
    }
}

#[component]
fn AddProvider(adding: RwSignal<bool>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let new = NewProvider {
            kind: match form.text("kind").as_str() {
                "radarr" => ProviderKind::Radarr,
                _ => ProviderKind::Sonarr,
            },
            name: form.text("name"),
            url: form.text("url"),
            api_key: form.text("apiKey"),
        };
        actor.run(
            async move { admin::create_provider(&new).await },
            move |()| {
                adding.try_set(false);
                actor.flash.info("Provider added.");
            },
        );
    };
    view! {
        <Card id="add-provider-card">
            <h3 class="mb-4 font-semibold">"New provider"</h3>
            <form id="add-provider-form" on:submit=submit>
                <div class="grid gap-x-4 sm:grid-cols-2">
                    <Select id="provider_kind" name="kind" label="Kind" choices=KINDS selected="sonarr" />
                    <Field id="provider_name" name="name" label="Name" placeholder="Sonarr" required=true />
                </div>
                <Field
                    id="provider_url"
                    name="url"
                    label="URL"
                    placeholder="http://localhost:8989/sonarr"
                    required=true
                />
                <Field
                    id="provider_api_key"
                    name="apiKey"
                    label="API key"
                    kind="password"
                    autocomplete="new-password"
                    required=true
                />
                <div class="flex gap-2">
                    <button class=primary() disabled=actor.busy>
                        "Add provider"
                    </button>
                    <button type="button" class=ghost(Size::Md) on:click=move |_| adding.set(false)>
                        "Cancel"
                    </button>
                </div>
            </form>
        </Card>
    }
}

// ---- testing one ----

#[derive(Clone)]
enum Test {
    Running,
    Connected,
    Failed(String),
}

type TestState = RwSignal<Option<Test>>;

fn run_test(
    state: TestState,
    flash: Flash,
    request: impl Future<Output = ApiResult<Option<String>>> + 'static,
) {
    state.set(Some(Test::Running));
    spawn_local(async move {
        let outcome = match request.await {
            Ok(None) => Some(Test::Connected),
            Ok(Some(error)) => Some(Test::Failed(error)),
            Err(error) => {
                flash.error(&error);
                None
            }
        };
        // The page may be gone by now.
        state.try_set(outcome);
    });
}

#[component]
fn TestButton(#[prop(into)] id: String, state: TestState, run: Callback<()>) -> impl IntoView {
    let running = Memo::new(move |_| state.with(|t| matches!(t, Some(Test::Running))));
    view! {
        <button
            id=id
            type="button"
            disabled=running
            class="cursor-pointer text-muted transition hover:text-accent disabled:cursor-wait"
            on:click=move |_| run.run(())
        >
            {move || if running.get() { "Testing…" } else { "Test" }}
        </button>
    }
}

/// `name` keeps the ids apart.
fn test_outcome(name: String, state: TestState) -> impl IntoView {
    move || match state.get() {
        Some(Test::Connected) => view! {
            <p id=format!("test-ok-{name}") class="mt-3 text-sm text-emerald-300">
                <Icon name="hero-check" class="size-4 align-[-2px]" />
                " Connected"
            </p>
        }
        .into_any(),
        Some(Test::Failed(error)) => view! {
            <p
                id=format!("test-error-{name}")
                class="mt-3 break-words font-mono text-xs text-danger"
            >
                {error}
            </p>
        }
        .into_any(),
        Some(Test::Running) | None => ().into_any(),
    }
}

// ---- one provider ----

/// Swaps the provider with the one `by` places away, if there is one.
fn swapped(providers: &[Provider], id: i64, by: isize) -> Option<Vec<i64>> {
    let mut ids: Vec<i64> = providers.iter().map(|p| p.id).collect();
    let from = ids.iter().position(|other| *other == id)?;
    let to = from.checked_add_signed(by).filter(|to| *to < ids.len())?;
    ids.swap(from, to);
    Some(ids)
}

#[component]
fn MoveButton(id: i64, by: isize, providers: Signal<Vec<Provider>>, actor: Actor) -> impl IntoView {
    let order = Memo::new(move |_| providers.with(|all| swapped(all, id, by)));
    let (name, label, icon) = if by < 0 {
        ("move-up", "Move up", "hero-arrow-up")
    } else {
        ("move-down", "Move down", "hero-arrow-down")
    };
    view! {
        <button
            id=format!("{name}-{id}")
            class=ghost(Size::Sm)
            aria-label=label
            disabled=move || order.with(Option::is_none)
            on:click=move |_| {
                if let Some(ids) = order.get_untracked() {
                    actor.run(admin::order_providers(ids), |()| {});
                }
            }
        >
            <Icon name=icon class="size-4" />
        </button>
    }
}

#[component]
fn ProviderCard(
    id: i64,
    provider: Memo<Provider>,
    providers: Signal<Vec<Provider>>,
    reload: Callback<()>,
) -> impl IntoView {
    let actor = use_actor(reload);
    let editing = RwSignal::new(false);
    let test = TestState::new(None);
    let kind = provider.with_untracked(|p| p.kind);
    let remote = kind != ProviderKind::Local;
    let kind = match kind {
        ProviderKind::Local => "NFO files",
        ProviderKind::Sonarr => "Sonarr",
        ProviderKind::Radarr => "Radarr",
    };
    let place = move || {
        let index = providers.with(|all| all.iter().position(|p| p.id == id));
        index.map(|index| index + 1)
    };
    let url = move || {
        provider
            .with(|p| p.url.clone())
            .map(|url| view! { <p class="mt-1 font-mono text-xs text-muted">{url}</p> })
    };
    let enabled = Memo::new(move |_| provider.with(|p| p.enabled));
    let off =
        move || (!enabled.get()).then(|| view! { <Tag text="Switched off" kind=TagKind::Plain /> });
    let toggle = move |_| {
        let changes = ProviderChanges {
            enabled: Some(!enabled.get_untracked()),
            ..Default::default()
        };
        actor.run(
            async move { admin::update_provider(id, &changes).await },
            |()| {},
        );
    };
    let remove = move |_| {
        if confirm(&format!(
            "Remove {}?",
            provider.with_untracked(|p| p.name.clone())
        )) {
            actor.tell("Removed.", admin::delete_provider(id));
        }
    };
    let run = Callback::new(move |()| run_test(test, actor.flash, admin::test_provider(id)));
    let form = move || {
        editing.get().then(
            || view! { <EditProvider provider=provider.get_untracked() editing test actor /> },
        )
    };
    view! {
        <Card
            id=format!("provider-{id}")
            muted=Signal::derive(move || !enabled.get() && !editing.get())
        >
            <header class="flex flex-wrap items-start justify-between gap-4">
                <div class="flex items-start gap-4">
                    <span class="mt-0.5 font-mono text-sm text-muted">{place}</span>
                    <div>
                        <h3 class="text-lg font-semibold">
                            {move || provider.with(|p| p.name.clone())}
                            <span class="mx-2 align-middle text-xs font-normal uppercase tracking-wide text-muted">
                                {kind}
                            </span>
                            {off}
                        </h3>
                        {url}
                    </div>
                </div>
                <div class="flex items-center gap-1">
                    <MoveButton id by=-1 providers actor />
                    <MoveButton id by=1 providers actor />
                </div>
            </header>
            <div class="mt-4 flex flex-wrap items-center gap-4 text-sm">
                {remote
                    .then(|| {
                        view! {
                            <TestButton id=format!("test-{id}") state=test run />
                            <button
                                id=format!("edit-{id}")
                                type="button"
                                aria-expanded=move || editing.get().to_string()
                                class=move || text_button(editing.get())
                                on:click=move |_| editing.update(|open| *open = !*open)
                            >
                                "Edit"
                            </button>
                        }
                    })}
                <button
                    id=format!("toggle-{id}")
                    type="button"
                    class=text_button(false)
                    on:click=toggle
                >
                    {move || if enabled.get() { "Switch off" } else { "Switch on" }}
                </button>
                {remote
                    .then(|| {
                        view! {
                            <button
                                id=format!("remove-{id}")
                                type="button"
                                class=REMOVE_CLASS
                                on:click=remove
                            >
                                "Remove"
                            </button>
                        }
                    })}
            </div>
            {test_outcome(id.to_string(), test)}
            {form}
        </Card>
    }
}

#[component]
fn EditProvider(
    provider: Provider,
    editing: RwSignal<bool>,
    test: TestState,
    actor: Actor,
) -> impl IntoView {
    let id = provider.id;
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let changes = ProviderChanges {
            name: Some(form.text("name")),
            url: Some(form.text("url")),
            // Blank keeps the saved one.
            api_key: form.filled("apiKey"),
            enabled: None,
        };
        actor.run(
            async move { admin::update_provider(id, &changes).await },
            move |()| {
                editing.try_set(false);
                test.try_set(None);
                actor.flash.info("Saved.");
            },
        );
    };
    view! {
        <form id=format!("edit-provider-{id}") class=PANEL_CLASS on:submit=submit>
            <Field
                id=format!("name-{id}")
                name="name"
                label="Name"
                value=provider.name
                required=true
            />
            <Field
                id=format!("url-{id}")
                name="url"
                label="URL"
                value=provider.url.unwrap_or_default()
                required=true
            />
            <Field
                id=format!("api-key-{id}")
                name="apiKey"
                label="API key"
                kind="password"
                placeholder="Unchanged"
                autocomplete="new-password"
            />
            <div class="flex gap-2">
                <button class=primary() disabled=actor.busy>
                    "Save"
                </button>
                <button type="button" class=ghost(Size::Md) on:click=move |_| editing.set(false)>
                    "Cancel"
                </button>
            </div>
        </form>
    }
}

// ---- fanart.tv ----

#[component]
fn FanartCard(fanart: Memo<Option<Fanart>>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let test = TestState::new(None);
    let run = Callback::new(move |()| run_test(test, actor.flash, admin::test_fanart()));
    let save = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let key = form.text("apiKey");
        actor.run(
            async move { admin::save_fanart_key(&key).await },
            move |()| {
                test.try_set(None);
                form.reset();
                actor.flash.info("Saved.");
            },
        );
    };
    let controls = move || {
        fanart.get().map(|Fanart { enabled }| {
            let remove = move |_| {
                if confirm("Remove fanart.tv?") {
                    test.set(None);
                    actor.tell("Removed.", admin::remove_fanart());
                }
            };
            view! {
                <div class="mt-4 flex flex-wrap items-center gap-4 text-sm">
                    <TestButton id="test-fanart" state=test run />
                    <button
                        id="toggle-fanart"
                        type="button"
                        class=text_button(false)
                        on:click=move |_| actor.run(admin::switch_fanart(!enabled), |()| {})
                    >
                        {if enabled { "Switch off" } else { "Switch on" }}
                    </button>
                    <button id="remove-fanart" type="button" class=REMOVE_CLASS on:click=remove>
                        "Remove"
                    </button>
                </div>
            }
        })
    };
    let off = Signal::derive(move || fanart.with(|f| f.as_ref().is_some_and(|f| !f.enabled)));
    let has_key = Memo::new(move |_| fanart.with(Option::is_some));
    let form = move || {
        let placeholder = if has_key.get() { "Unchanged" } else { "" };
        view! {
            <form id="fanart-form" on:submit=save>
                <Field
                    id="fanart_api_key"
                    name="apiKey"
                    label="API key"
                    kind="password"
                    placeholder
                    autocomplete="new-password"
                    required=true
                />
                <button class=primary() disabled=actor.busy>
                    "Save"
                </button>
            </form>
        }
    };
    view! {
        <Card id="fanart-card" muted=off>
            <h3 class="mb-4 text-lg font-semibold">
                "fanart.tv "
                {move || off.get().then(|| view! { <Tag text="Switched off" kind=TagKind::Plain /> })}
            </h3>
            {form}
            {controls}
            {test_outcome("fanart".to_string(), test)}
        </Card>
    }
}
