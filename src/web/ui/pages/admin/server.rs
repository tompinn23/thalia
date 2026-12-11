//! The server's settings, and the addresses apps may reach it at: automatic until an admin
//! adds or removes one, then the `server.endpoints` setting.

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use super::{SettingsValues, admin, ghost, primary, save_settings, settings_form};
use crate::error::ApiError;
use crate::server::settings::{Setting, SettingError};
use crate::server::{DetectedAddress, SystemInfo};
use crate::web::ui::components::{CardKind, Input, Size, card, meta, section};
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const ENDPOINTS_KEY: &str = "server.endpoints";

#[derive(Deserialize)]
pub struct EndpointForm {
    url: String,
}

#[derive(Event)]
pub enum ServerEvent {
    #[event(form)]
    SaveSettings(SettingsValues),
    DetectAddresses,
    #[event(form)]
    AddEndpoint(EndpointForm),
    AddDetected {
        url: String,
    },
    RemoveEndpoint {
        url: String,
    },
    ResetEndpoints,
}

pub struct Server {
    info: SystemInfo,
    /// Without the endpoints, which have their own card.
    settings: Vec<Setting>,
    endpoints: Vec<String>,
    saved: bool,
    suggestions: Option<Vec<DetectedAddress>>,
}

fn dom_key(url: &str) -> String {
    url.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

async fn fetch(cx: &Cx<'_>, suggestions: Option<Vec<DetectedAddress>>) -> ViewResult<Server> {
    let mut settings = cx.app.server_settings.list(&["server"]).await?;
    let saved = settings
        .iter()
        .any(|s| s.key == ENDPOINTS_KEY && s.value.is_some());
    settings.retain(|s| s.key != ENDPOINTS_KEY);
    let endpoints = cx.app.server_info.endpoints();
    let suggestions = suggestions.map(|mut found| {
        found.retain(|address| !endpoints.contains(&address.url));
        found
    });
    Ok(Server {
        info: cx.app.server_info.system_info().map_err(ApiError::from)?,
        settings,
        endpoints,
        saved,
        suggestions,
    })
}

/// Saves the list of addresses; None goes back to the automatic one.
async fn save_endpoints(cx: &mut Cx<'_>, urls: Option<Vec<String>>) -> ViewResult<()> {
    let scope = cx.viewer.scope();
    let value = urls.map(|urls| urls.join(","));
    match cx
        .app
        .server_settings
        .save_setting(&scope, ENDPOINTS_KEY, value.as_deref())
        .await
    {
        Ok(_) => Ok(()),
        Err(error @ SettingError::Db(_)) => Err(error.into()),
        Err(error) => {
            cx.flash.error(error);
            Ok(())
        }
    }
}

impl Server {
    fn with(&self, url: &str) -> Vec<String> {
        let mut urls = self.endpoints.clone();
        urls.push(url.to_string());
        urls
    }

    fn endpoints_card(&self) -> Rendered {
        let reset = self.saved.then(|| {
            html! {
                <button id="reset-endpoints" class={ghost(Size::Sm)} phx-click={ServerEvent::ResetEndpoints}>
                    "Back to automatic"
                </button>
            }
        });
        let removable = self.endpoints.len() > 1;
        let rows = keyed(
            &self.endpoints,
            |url| url.to_string(),
            |url| {
                let key = dom_key(url);
                let remove = removable.then(|| {
                    html! {
                        <button
                            id={format!("remove-endpoint-{key}")}
                            class={ghost(Size::Sm)}
                            phx-click={ServerEvent::RemoveEndpoint { url: url.clone() }}
                        >
                            "Remove"
                        </button>
                    }
                });
                html! {
                    <li id={format!("endpoint-{key}")} class="flex items-center justify-between px-3 py-2">
                        <code class="text-sm">{url.as_str()}</code>
                        {remove}
                    </li>
                }
            },
        );
        let content = html! {
            <div class="flex flex-wrap items-baseline justify-between gap-3">
                <h3 class="font-semibold">"Addresses apps can use"</h3>
                <div class="flex gap-2">
                    {reset}
                    <button
                        id="detect-addresses"
                        class={ghost(Size::Sm)}
                        phx-click={ServerEvent::DetectAddresses}
                        phx-disable-with="Detecting…"
                    >
                        "Detect addresses"
                    </button>
                </div>
            </div>
            <ul class="mt-3 divide-y divide-line border border-line">{rows}</ul>
            <form id="add-endpoint-form" phx-submit={ServerEvent::ADD_ENDPOINT} class="mt-4 flex items-end gap-2">
                <div class="grow">
                    {Input {
                        id: "endpoint_url",
                        name: "url",
                        label: Some("Add an address"),
                        placeholder: Some("https://media.example.com"),
                        ..Default::default()
                    }
                    .render()}
                </div>
                <button id="add-endpoint" class={format!("mb-3 {}", primary())}>"Add"</button>
            </form>
        };
        card(Some("endpoints"), CardKind::Normal, content)
    }

    fn detected_card(found: &[DetectedAddress]) -> Rendered {
        let none = found
            .is_empty()
            .then(|| meta("Every address found is listed already."));
        let rows = keyed(
            found,
            |address| address.url.clone(),
            |address| {
                let key = dom_key(&address.url);
                html! {
                    <li id={format!("detected-{key}")} class="flex items-center justify-between px-3 py-2">
                        <div>
                            <code class="text-sm">{address.url.as_str()}</code>
                            <span class="ml-2 text-xs text-muted">{address.interface_name.as_str()}</span>
                        </div>
                        <button
                            id={format!("add-detected-{key}")}
                            class={ghost(Size::Sm)}
                            phx-click={ServerEvent::AddDetected { url: address.url.clone() }}
                        >
                            "Add"
                        </button>
                    </li>
                }
            },
        );
        let content = html! {
            <h3 class="font-semibold">"Addresses found"</h3>
            {none}
            <ul class="mt-3 divide-y divide-line border border-line">{rows}</ul>
        };
        card(Some("detected-addresses"), CardKind::Normal, content)
    }
}

impl Page for Server {
    type Params = ();
    type Event = ServerEvent;
    const ACCESS: Access = Access::Admin;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(fetch(cx, None).await?))
    }

    async fn handle(self, cx: &mut Cx<'_>, event: ServerEvent) -> ViewResult<(Self, Go)> {
        let mut suggestions = self.suggestions.clone();
        match event {
            ServerEvent::SaveSettings(values) => save_settings(cx, &self.settings, &values).await?,
            ServerEvent::DetectAddresses => {
                suggestions = Some(cx.app.server_info.detected_addresses().await);
            }
            ServerEvent::AddEndpoint(form) => {
                save_endpoints(cx, Some(self.with(&form.url))).await?
            }
            ServerEvent::AddDetected { url } => save_endpoints(cx, Some(self.with(&url))).await?,
            ServerEvent::RemoveEndpoint { url } => {
                let mut urls = self.endpoints.clone();
                urls.retain(|other| *other != url);
                save_endpoints(cx, Some(urls)).await?
            }
            ServerEvent::ResetEndpoints => save_endpoints(cx, None).await?,
        }
        Ok((fetch(cx, suggestions).await?, Go::Stay))
    }

    fn title(&self) -> String {
        "Server".into()
    }

    fn path(&self) -> String {
        "/admin/server".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let info = html! {
            <h3 class="font-semibold">{self.info.name.as_str()}</h3>
            <div class="mt-1">{meta(self.info.version.as_str())}</div>
        };
        let content = html! {
            {card(Some("server-info"), CardKind::Normal, info)}
            {self.endpoints_card()}
            {self.suggestions.as_deref().map(Self::detected_card)}
            {settings_form("server-settings", &self.settings, ServerEvent::SAVE_SETTINGS)}
        };
        admin(section("server", "Server", None, content))
    }
}
