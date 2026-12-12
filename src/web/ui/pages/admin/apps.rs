//! The OAuth applications that may sign people in. All are public: no secrets, PKCE or the
//! device flow instead.

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use super::{admin, danger, ghost, primary};
use crate::apps::{AppsError, Client, DEVICE_GRANT, NewClient, scopes};
use crate::web::ui::components::{
    CardKind, Input, Size, TagKind, card, empty, fragments, section, tag, textarea,
};
use crate::web::ui::helpers::ago;
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const GRANTS: [(&str, &str); 3] = [
    ("authorization_code", "Sign-in page (authorization code)"),
    ("refresh_token", "Stay signed in (refresh tokens)"),
    (DEVICE_GRANT, "TV / device code"),
];

#[derive(Deserialize)]
pub struct AddForm {
    name: String,
    /// One per line.
    #[serde(default)]
    redirect_uris: String,
    #[serde(default)]
    grant_types: Vec<String>,
    #[serde(default)]
    scopes: Vec<String>,
}

#[derive(Event)]
pub enum AppsEvent {
    ShowAdd,
    HideAdd,
    #[event(form)]
    Create(AddForm),
    Delete {
        id: String,
    },
}

pub struct Apps {
    clients: Vec<Client>,
    adding: bool,
}

fn grant_label(grant: &str) -> String {
    if grant == DEVICE_GRANT {
        "device code".to_string()
    } else {
        grant.replace('_', " ")
    }
}

fn tick(name: &str, value: &str, checked: bool, label: Rendered) -> Rendered {
    html! {
        <label class="flex items-center gap-2 text-sm">
            <input type="checkbox" name={name} value={value} checked={checked} class="size-4 accent-accent">
            {label}
        </label>
    }
}

fn add_card() -> Rendered {
    let grants = GRANTS
        .iter()
        .map(|(value, label)| {
            tick(
                "grant_types",
                value,
                *value != DEVICE_GRANT,
                html! { <span>{*label}</span> },
            )
        })
        .collect();
    let scopes = scopes()
        .iter()
        .map(|scope| {
            tick(
                "scopes",
                scope,
                scope != "admin" && scope != "library:manage",
                html! { <code>{scope.as_str()}</code> },
            )
        })
        .collect();
    let legend = "mb-1 text-xs font-semibold uppercase tracking-wide text-muted";
    let content = html! {
        <h3 class="mb-4 font-semibold">"Register an app"</h3>
        <form id="register-app-form" phx-submit={AppsEvent::CREATE}>
            {Input {
                id: "client_name",
                name: "name",
                label: Some("Name"),
                placeholder: Some("Shown on the sign-in page"),
                required: true,
                ..Default::default()
            }
            .render()}
            {textarea("client_redirect_uris", "redirect_uris", "Redirect URIs", "", 3)}
            <p class="-mt-2 mb-4 text-xs text-muted">
                "One per line. https, http to localhost only, or an app's own scheme."
            </p>
            <fieldset class="mb-4">
                <legend class={legend}>"Grants"</legend>
                {fragments(grants)}
            </fieldset>
            <fieldset class="mb-4">
                <legend class={legend}>"Scopes it may be granted"</legend>
                <div class="grid grid-cols-2 sm:grid-cols-3">{fragments(scopes)}</div>
                <p class="text-xs text-muted">"People still only get what their role allows."</p>
            </fieldset>
            <div class="flex gap-2">
                <button class={primary()} phx-disable-with="Registering…">"Register"</button>
                <button type="button" class={ghost(Size::Md)} phx-click={AppsEvent::HideAdd}>"Cancel"</button>
            </div>
        </form>
    };
    card(Some("register-app-card"), CardKind::Normal, content)
}

fn client_card(client: &Client) -> Rendered {
    let built_in = client.built_in.then(|| tag(TagKind::Accent, "built in"));
    let remove = (!client.built_in).then(|| {
        let confirm = format!(
            "Remove {}? Everyone using it is signed out.",
            client.client_id
        );
        html! {
            <button
                class={danger(Size::Sm)}
                phx-click={AppsEvent::Delete { id: client.client_id.clone() }}
                data-confirm={confirm}
            >
                "Remove"
            </button>
        }
    });
    let tags = |values: Vec<String>| {
        fragments(
            values
                .into_iter()
                .map(|value| tag(TagKind::Plain, value))
                .collect(),
        )
    };
    let redirects = (!client.redirect_uris.0.is_empty()).then(|| {
        let uris = client
            .redirect_uris
            .0
            .iter()
            .map(|uri| html! { <code class="block text-xs">{uri.as_str()}</code> })
            .collect();
        html! {
            <dt class="text-muted">"Redirects"</dt>
            <dd>{fragments(uris)}</dd>
        }
    });
    let added = format!(" · added {}", ago(client.inserted_at.0));
    let content = html! {
        <header class="flex flex-wrap items-start justify-between gap-3">
            <div>
                <h3 class="flex flex-wrap items-center gap-2 font-semibold">
                    {client.name.as_str()}
                    {built_in}
                </h3>
                <p class="text-sm text-muted"><code>{client.client_id.as_str()}</code> {added}</p>
            </div>
            {remove}
        </header>
        <dl class="mt-4 grid grid-cols-[6rem_1fr] gap-y-2 text-sm">
            <dt class="text-muted">"Scopes"</dt>
            <dd class="flex flex-wrap gap-1">{tags(client.scopes.0.clone())}</dd>
            <dt class="text-muted">"Grants"</dt>
            <dd class="flex flex-wrap gap-1">
                {tags(client.grant_types.0.iter().map(|g| grant_label(g)).collect())}
            </dd>
            {redirects}
        </dl>
    };
    card(
        Some(&format!("app-{}", client.client_id)),
        CardKind::Normal,
        content,
    )
}

impl Page for Apps {
    type Params = ();
    type Event = AppsEvent;
    const ACCESS: Access = Access::Admin;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Apps {
            clients: cx.app.apps.list_clients().await?,
            adding: false,
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: AppsEvent) -> ViewResult<(Self, Go)> {
        let scope = cx.viewer.scope();
        let result = match event {
            AppsEvent::ShowAdd => {
                self.adding = true;
                return Ok((self, Go::Stay));
            }
            AppsEvent::HideAdd => {
                self.adding = false;
                return Ok((self, Go::Stay));
            }
            AppsEvent::Create(form) => {
                let new = NewClient {
                    name: form.name,
                    redirect_uris: form
                        .redirect_uris
                        .split_whitespace()
                        .map(String::from)
                        .collect(),
                    scopes: form.scopes,
                    grant_types: form.grant_types,
                };
                let result = cx.app.apps.create_client(&scope, &new).await.map(drop);
                self.adding = result.is_err();
                result
            }
            AppsEvent::Delete { id } => cx.app.apps.delete_client(&scope, &id).await,
        };
        match result {
            Ok(()) => {}
            Err(error @ AppsError::Db(_)) => return Err(error.into()),
            Err(error) => cx.flash.error(error),
        }
        self.clients = cx.app.apps.list_clients().await?;
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        "Apps".into()
    }

    fn path(&self) -> String {
        "/admin/apps".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let actions = (!self.adding).then(|| {
            html! {
                <button id="register-app" class={primary()} phx-click={AppsEvent::ShowAdd}>"Register app"</button>
            }
        });
        let add = self.adding.then(add_card);
        let none = self
            .clients
            .is_empty()
            .then(|| empty("no-apps", "No apps registered."));
        let cards = keyed(&self.clients, |c| c.client_id.clone(), client_card);
        let content = html! { {add} {none} {cards} };
        admin(section("apps", "Apps", actions, content))
    }
}
