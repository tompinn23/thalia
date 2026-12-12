//! Metadata: the providers asked about each show, season and movie, in chain order. Add a
//! Sonarr or Radarr, edit, reorder, switch off, remove, and test that one answers. fanart.tv,
//! which only supplies artwork, has its own card under them.

use std::collections::HashMap;

use futures::FutureExt;
use futures::future::BoxFuture;
use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use super::{admin, ghost, primary, text_button};
use crate::db::models::MetadataProvider;
use crate::metadata::{NewKind, NewProvider, ProviderError, ProviderUpdate, test_provider};
use crate::validation::FieldErrors;
use crate::web::ui::components::{
    CardKind, Input, Size, card, choice, icon, meta, section, select,
};
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};
use crate::webhooks::Webhooks;

#[derive(Clone, Deserialize)]
pub struct AddForm {
    kind: NewKind,
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    api_key: String,
}

#[derive(Deserialize)]
pub struct EditForm {
    provider_id: i64,
    name: String,
    url: Option<String>,
    /// Blank keeps the saved key, which is never sent to the page.
    #[serde(default)]
    api_key: String,
}

#[derive(Deserialize)]
pub struct FanartForm {
    api_key: String,
}

#[derive(Event)]
pub enum MetadataEvent {
    #[event(form)]
    SaveFanart(FanartForm),
    ToggleFanart,
    RemoveFanart,
    ShowAdd,
    HideAdd,
    #[event(form)]
    ChangeAdd(AddForm),
    #[event(form)]
    Create(AddForm),
    Edit {
        id: i64,
    },
    CancelEdit,
    #[event(form)]
    Save(EditForm),
    Toggle {
        id: i64,
    },
    Move {
        id: i64,
        by: i64,
    },
    Remove {
        id: i64,
    },
    Test {
        id: i64,
    },
    /// The result of a test.
    Tested {
        id: i64,
        error: Option<String>,
    },
}

enum Test {
    Running,
    Connected,
    Failed(String),
}

pub struct Metadata {
    providers: Vec<MetadataProvider>,
    webhooks: Webhooks,
    fanart: Option<MetadataProvider>,
    fanart_errors: FieldErrors,
    add: Option<(AddForm, FieldErrors)>,
    editing: Option<(i64, FieldErrors)>,
    tests: HashMap<i64, Test>,
    /// The provider to test once the event is handled.
    to_test: Option<MetadataProvider>,
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "sonarr" => "Sonarr",
        "radarr" => "Radarr",
        _ => "Local",
    }
}

/// What to put in Sonarr's and Radarr's webhook settings.
fn webhook_card(webhooks: &Webhooks) -> Rendered {
    let rows = [
        ("webhook-url", "URL", webhooks.url()),
        ("webhook-username", "Username", "thalia"),
        ("webhook-password", "Password", webhooks.password()),
    ];
    let rows = keyed(
        rows,
        |(id, ..)| *id,
        |(id, label, value)| {
            html! {
                <dt class="text-muted">{label}</dt>
                <dd id={id} class="select-all break-all font-mono">{value}</dd>
            }
        },
    );
    let content = html! {
        <h3 class="mb-4 text-lg font-semibold">"Sonarr and Radarr webhook"</h3>
        <dl class="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">{rows}</dl>
    };
    card(Some("webhook-card"), CardKind::Normal, content)
}

fn blank_form() -> AddForm {
    AddForm {
        kind: NewKind::Sonarr,
        name: String::new(),
        url: String::new(),
        api_key: String::new(),
    }
}

fn add_card(form: &AddForm, errors: &FieldErrors) -> Rendered {
    let kinds = [choice("Sonarr", "sonarr"), choice("Radarr", "radarr")];
    let kind = match form.kind {
        NewKind::Sonarr => "sonarr",
        NewKind::Radarr => "radarr",
    };
    let content = html! {
        <h3 class="mb-4 font-semibold">"New provider"</h3>
        <form id="add-provider-form" phx-change={MetadataEvent::CHANGE_ADD} phx-submit={MetadataEvent::CREATE}>
            <div class="grid gap-x-4 sm:grid-cols-2">
                {select("provider_config_kind", "kind", Some("Kind"), &kinds, kind, None)}
                {Input {
                    id: "provider_config_name",
                    name: "name",
                    label: Some("Name"),
                    value: &form.name,
                    errors: errors.get("name"),
                    placeholder: Some("Sonarr"),
                    required: true,
                    ..Default::default()
                }
                .render()}
            </div>
            {Input {
                id: "provider_config_url",
                name: "url",
                label: Some("URL"),
                value: &form.url,
                errors: errors.get("url"),
                placeholder: Some("http://localhost:8989"),
                required: true,
                ..Default::default()
            }
            .render()}
            <p class="-mt-2 mb-4 text-xs text-muted">"Include any URL base, e.g. /sonarr."</p>
            {Input {
                id: "provider_config_api_key",
                name: "api_key",
                kind: "password",
                label: Some("API key"),
                value: &form.api_key,
                errors: errors.get("api_key"),
                autocomplete: Some("off"),
                required: true,
                ..Default::default()
            }
            .render()}
            <p class="-mt-2 mb-4 text-xs text-muted">"In Settings → General → Security."</p>
            <div class="flex gap-2">
                <button class={primary()} phx-disable-with="Adding…">"Add provider"</button>
                <button type="button" class={ghost(Size::Md)} phx-click={MetadataEvent::HideAdd}>"Cancel"</button>
            </div>
        </form>
    };
    card(Some("add-provider-card"), CardKind::Normal, content)
}

fn edit_form(provider: &MetadataProvider, errors: &FieldErrors) -> Rendered {
    let id = provider.id;
    let url = Input {
        id: &format!("url-{id}"),
        name: "url",
        label: Some("URL"),
        value: provider.url.as_deref().unwrap_or_default(),
        errors: errors.get("url"),
        required: true,
        ..Default::default()
    }
    .render();
    html! {
        <form id={format!("edit-provider-{id}")} phx-submit={MetadataEvent::SAVE} class="mt-4 border-t border-line pt-4">
            <input type="hidden" name="provider_id" value={id}>
            {Input {
                id: &format!("name-{id}"),
                name: "name",
                label: Some("Name"),
                value: &provider.name,
                errors: errors.get("name"),
                required: true,
                ..Default::default()
            }
            .render()}
            {url}
            {Input {
                id: &format!("api-key-{id}"),
                name: "api_key",
                kind: "password",
                label: Some("API key"),
                errors: errors.get("api_key"),
                placeholder: Some("Unchanged"),
                autocomplete: Some("off"),
                ..Default::default()
            }
            .render()}
            <div class="flex gap-2">
                <button class={primary()} phx-disable-with="Saving…">"Save"</button>
                <button type="button" class={ghost(Size::Md)} phx-click={MetadataEvent::CancelEdit}>"Cancel"</button>
            </div>
        </form>
    }
}

impl Metadata {
    fn provider_card(&self, index: usize, provider: &MetadataProvider) -> Rendered {
        let id = provider.id;
        let remote = provider.kind != "local";
        let editing = self.editing.as_ref().filter(|(open, _)| *open == id);
        let test = self.tests.get(&id);
        let running = matches!(test, Some(Test::Running));
        let url = provider
            .url
            .as_ref()
            .map(|url| html! { <p class="mt-1 font-mono text-xs text-muted">{url.as_str()}</p> });
        let about = (!remote).then(|| {
            meta("The .nfo files next to the media, as Sonarr, Radarr, Kodi and Jellyfin write them.")
        });
        let off = (!provider.enabled).then(|| meta("Switched off."));
        let test_button = remote.then(|| {
            html! {
                <button
                    id={format!("test-{id}")}
                    type="button"
                    phx-click={MetadataEvent::Test { id }}
                    disabled={running}
                    class="cursor-pointer text-muted transition hover:text-accent disabled:cursor-wait"
                >
                    {if running { "Testing…" } else { "Test" }}
                </button>
            }
        });
        let edit_button = remote.then(|| {
            html! {
                <button
                    id={format!("edit-{id}")}
                    type="button"
                    phx-click={MetadataEvent::Edit { id }}
                    aria-expanded={editing.is_some().to_string()}
                    class={text_button(editing.is_some())}
                >
                    "Edit"
                </button>
            }
        });
        let remove_button = remote.then(|| {
            html! {
                <button
                    id={format!("remove-{id}")}
                    type="button"
                    phx-click={MetadataEvent::Remove { id }}
                    data-confirm={format!("Remove {}?", provider.name)}
                    class="cursor-pointer text-muted transition hover:text-danger"
                >
                    "Remove"
                </button>
            }
        });
        let connected = matches!(test, Some(Test::Connected)).then(|| {
            html! {
                <span id={format!("test-ok-{id}")} class="text-emerald-300">
                    {icon("hero-check", "size-4 align-[-2px]")}
                    " Connected"
                </span>
            }
        });
        let failed = match test {
            Some(Test::Failed(error)) => Some(html! {
                <p id={format!("test-error-{id}")} class="mt-3 break-words font-mono text-xs text-danger">
                    {error.as_str()}
                </p>
            }),
            _ => None,
        };
        let content = html! {
            <header class="flex flex-wrap items-start justify-between gap-4">
                <div class="flex items-start gap-4">
                    <span class="mt-0.5 font-mono text-sm text-muted">{index + 1}</span>
                    <div>
                        <h3 class="text-lg font-semibold">
                            {provider.name.as_str()}
                            <span class="ml-2 align-middle text-xs font-normal uppercase tracking-wide text-muted">
                                {kind_label(&provider.kind)}
                            </span>
                        </h3>
                        {url}
                        {about}
                        {off}
                    </div>
                </div>
                <div class="flex items-center gap-1">
                    <button
                        id={format!("move-up-{id}")}
                        class={ghost(Size::Sm)}
                        phx-click={MetadataEvent::Move { id, by: -1 }}
                        disabled={index == 0}
                        aria-label="Move up"
                    >
                        {icon("hero-arrow-up", "size-4")}
                    </button>
                    <button
                        id={format!("move-down-{id}")}
                        class={ghost(Size::Sm)}
                        phx-click={MetadataEvent::Move { id, by: 1 }}
                        disabled={index + 1 == self.providers.len()}
                        aria-label="Move down"
                    >
                        {icon("hero-arrow-down", "size-4")}
                    </button>
                </div>
            </header>
            <div class="mt-4 flex flex-wrap items-center gap-4 text-sm">
                {test_button}
                {edit_button}
                <button
                    id={format!("toggle-{id}")}
                    type="button"
                    phx-click={MetadataEvent::Toggle { id }}
                    class={text_button(false)}
                >
                    {if provider.enabled { "Switch off" } else { "Switch on" }}
                </button>
                {remove_button}
                {connected}
            </div>
            {failed}
            {editing.map(|(_, errors)| edit_form(provider, errors))}
        };
        let kind = if !provider.enabled && editing.is_none() {
            CardKind::Muted
        } else {
            CardKind::Normal
        };
        card(Some(&format!("provider-{id}")), kind, content)
    }

    fn find(&self, id: i64) -> Option<&MetadataProvider> {
        self.providers
            .iter()
            .chain(&self.fanart)
            .find(|p| p.id == id)
    }

    fn fanart_card(&self) -> Rendered {
        let saved = self.fanart.as_ref();
        let controls = saved.map(|fanart| {
            let id = fanart.id;
            let test = self.tests.get(&id);
            let running = matches!(test, Some(Test::Running));
            let connected = matches!(test, Some(Test::Connected)).then(|| {
                html! {
                    <span id={format!("test-ok-{id}")} class="text-emerald-300">
                        {icon("hero-check", "size-4 align-[-2px]")}
                        " Connected"
                    </span>
                }
            });
            let failed = match test {
                Some(Test::Failed(error)) => Some(html! {
                    <p id={format!("test-error-{id}")} class="mt-3 break-words font-mono text-xs text-danger">
                        {error.as_str()}
                    </p>
                }),
                _ => None,
            };
            html! {
                <div class="mt-4 flex flex-wrap items-center gap-4 text-sm">
                    <button
                        id={format!("test-{id}")}
                        type="button"
                        phx-click={MetadataEvent::Test { id }}
                        disabled={running}
                        class="cursor-pointer text-muted transition hover:text-accent disabled:cursor-wait"
                    >
                        {if running { "Testing…" } else { "Test" }}
                    </button>
                    <button
                        id="toggle-fanart"
                        type="button"
                        phx-click={MetadataEvent::ToggleFanart}
                        class={text_button(false)}
                    >
                        {if fanart.enabled { "Switch off" } else { "Switch on" }}
                    </button>
                    <button
                        id="remove-fanart"
                        type="button"
                        phx-click={MetadataEvent::RemoveFanart}
                        data-confirm="Remove fanart.tv?"
                        class="cursor-pointer text-muted transition hover:text-danger"
                    >
                        "Remove"
                    </button>
                    {connected}
                </div>
                {failed}
            }
        });
        let off = saved
            .is_some_and(|f| !f.enabled)
            .then(|| meta("Switched off."));
        let content = html! {
            <h3 class="mb-4 text-lg font-semibold">"fanart.tv"</h3>
            {off}
            <form id="fanart-form" phx-submit={MetadataEvent::SAVE_FANART}>
                {Input {
                    id: "fanart_api_key",
                    name: "api_key",
                    kind: "password",
                    label: Some("API key"),
                    errors: self.fanart_errors.get("api_key"),
                    placeholder: saved.map(|_| "Unchanged"),
                    autocomplete: Some("off"),
                    required: true,
                    ..Default::default()
                }
                .render()}
                <button class={primary()} phx-disable-with="Saving…">"Save"</button>
            </form>
            {controls}
        };
        let kind = match saved {
            Some(f) if !f.enabled => CardKind::Muted,
            _ => CardKind::Normal,
        };
        card(Some("fanart-card"), kind, content)
    }

    /// The ids in chain order with `id` moved `by` places.
    fn moved(&self, id: i64, by: i64) -> Vec<i64> {
        let mut ids: Vec<i64> = self.providers.iter().map(|p| p.id).collect();
        let from = ids.iter().position(|other| *other == id);
        let to = from.and_then(|from| usize::try_from(from as i64 + by).ok());
        if let (Some(from), Some(to)) = (from, to)
            && to < ids.len()
        {
            ids.swap(from, to);
        }
        ids
    }

    async fn change(&mut self, cx: &mut Cx<'_>, event: MetadataEvent) -> ViewResult<()> {
        let providers = &cx.app.metadata;
        let result = match event {
            MetadataEvent::SaveFanart(form) => {
                match providers.save_fanart_key(&form.api_key).await {
                    Ok(()) => {
                        self.fanart_errors = FieldErrors::new();
                        if let Some(fanart) = &self.fanart {
                            self.tests.remove(&fanart.id);
                        }
                        Ok(Some("Saved.".to_string()))
                    }
                    Err(ProviderError::Invalid(errors)) => {
                        self.fanart_errors = errors;
                        return Ok(());
                    }
                    Err(error) => Err(error),
                }
            }
            MetadataEvent::ToggleFanart => {
                let Some(enabled) = self.fanart.as_ref().map(|f| f.enabled) else {
                    return Ok(());
                };
                providers.set_fanart_enabled(!enabled).await?;
                let message = if enabled {
                    "Switched off."
                } else {
                    "Switched on."
                };
                Ok(Some(message.to_string()))
            }
            MetadataEvent::RemoveFanart => {
                providers.remove_fanart().await?;
                Ok(Some("Removed.".to_string()))
            }
            MetadataEvent::Create(form) => {
                let new = NewProvider {
                    kind: form.kind,
                    name: form.name.clone(),
                    url: Some(form.url.clone()),
                    api_key: Some(form.api_key.clone()),
                    enabled: None,
                };
                match providers.create_provider(new).await {
                    Ok(provider) => {
                        self.add = None;
                        Ok(Some(format!(
                            "{} added. Test it to check the URL and key.",
                            provider.name
                        )))
                    }
                    Err(ProviderError::Invalid(errors)) => {
                        self.add = Some((form, errors));
                        return Ok(());
                    }
                    Err(error) => Err(error),
                }
            }
            MetadataEvent::Save(form) => {
                let update = ProviderUpdate {
                    name: Some(form.name),
                    url: form.url,
                    api_key: (!form.api_key.is_empty()).then_some(form.api_key),
                    enabled: None,
                };
                match providers.update_provider(form.provider_id, update).await {
                    Ok(provider) => {
                        self.editing = None;
                        self.tests.remove(&provider.id);
                        Ok(Some("Saved.".to_string()))
                    }
                    Err(ProviderError::Invalid(errors)) => {
                        self.editing = Some((form.provider_id, errors));
                        return Ok(());
                    }
                    Err(error) => Err(error),
                }
            }
            MetadataEvent::Toggle { id } => {
                let Some(enabled) = self.find(id).map(|p| p.enabled) else {
                    return Ok(());
                };
                let update = ProviderUpdate {
                    enabled: Some(!enabled),
                    ..Default::default()
                };
                providers.update_provider(id, update).await.map(|_| {
                    Some(
                        if enabled {
                            "Switched off."
                        } else {
                            "Switched on."
                        }
                        .to_string(),
                    )
                })
            }
            MetadataEvent::Move { id, by } => providers
                .reorder_providers(&self.moved(id, by))
                .await
                .map(|()| None),
            MetadataEvent::Remove { id } => providers
                .delete_provider(id)
                .await
                .map(|_| Some("Removed.".to_string())),
            _ => return Ok(()),
        };
        match result {
            Ok(Some(message)) => cx.flash.info(message),
            Ok(None) => {}
            Err(error @ ProviderError::Db(_)) => return Err(error.into()),
            Err(error) => cx.flash.error(error),
        }
        self.providers = cx.app.metadata.list_providers().await?;
        self.fanart = cx.app.metadata.fanart().await?;
        Ok(())
    }
}

impl Page for Metadata {
    type Params = ();
    type Event = MetadataEvent;
    const ACCESS: Access = Access::Admin;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Metadata {
            providers: cx.app.metadata.list_providers().await?,
            webhooks: cx.app.webhooks.clone(),
            fanart: cx.app.metadata.fanart().await?,
            fanart_errors: FieldErrors::new(),
            add: None,
            editing: None,
            tests: HashMap::new(),
            to_test: None,
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: MetadataEvent) -> ViewResult<(Self, Go)> {
        match event {
            MetadataEvent::ShowAdd => self.add = Some((blank_form(), FieldErrors::new())),
            MetadataEvent::HideAdd => self.add = None,
            MetadataEvent::ChangeAdd(form) => self.add = Some((form, FieldErrors::new())),
            MetadataEvent::Edit { id } => {
                let open = self.editing.as_ref().is_some_and(|(open, _)| *open == id);
                self.editing = (!open).then(|| (id, FieldErrors::new()));
            }
            MetadataEvent::CancelEdit => self.editing = None,
            MetadataEvent::Test { id } => {
                self.to_test = self.find(id).cloned();
                if self.to_test.is_some() {
                    self.tests.insert(id, Test::Running);
                }
            }
            MetadataEvent::Tested { id, error } => {
                let result = error.map_or(Test::Connected, Test::Failed);
                self.tests.insert(id, result);
            }
            change => self.change(cx, change).await?,
        }
        Ok((self, Go::Stay))
    }

    fn work(&mut self) -> Option<BoxFuture<'static, MetadataEvent>> {
        let provider = self.to_test.take()?;
        Some(
            async move {
                let error = test_provider(&provider).await.err();
                MetadataEvent::Tested {
                    id: provider.id,
                    error,
                }
            }
            .boxed(),
        )
    }

    fn title(&self) -> String {
        "Metadata".into()
    }

    fn path(&self) -> String {
        "/admin/metadata".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let actions = self.add.is_none().then(|| {
            html! {
                <button id="add-provider" class={primary()} phx-click={MetadataEvent::ShowAdd}>
                    "Add provider"
                </button>
            }
        });
        let add = self
            .add
            .as_ref()
            .map(|(form, errors)| add_card(form, errors));
        let cards = keyed(
            self.providers.iter().enumerate(),
            |(_, provider)| provider.id,
            |(index, provider)| self.provider_card(index, provider),
        );
        let content = html! {
            {meta("Asked in this order about every show, season and movie. Earlier providers win; later ones only fill in what's still missing.")}
            {add}
            {cards}
            {self.fanart_card()}
            {webhook_card(&self.webhooks)}
        };
        admin(section("metadata", "Metadata", actions, content))
    }
}
