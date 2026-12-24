//! The OAuth applications that may sign people in. All are public: no secrets, PKCE or the
//! device flow instead.

use leptos::ev;
use leptos::prelude::*;

use super::{AddButton, Admin, Live, danger, ghost, live, primary, use_actor};
use crate::api::admin::{self, App, NewApp};
use crate::components::{
    Card, FIELD_CLASS, LABEL_CLASS, Nothing, Section, Size, Tag, TagKind, confirm,
};
use crate::form::{Field, Submitted};
use crate::format::since;

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

/// (grant, label, ticked at first)
const GRANTS: [(&str, &str, bool); 3] = [
    (
        "authorization_code",
        "Sign-in page (authorization code)",
        true,
    ),
    ("refresh_token", "Stay signed in (refresh tokens)", true),
    (DEVICE_GRANT, "TV / device code", false),
];

/// (scope, ticked at first)
const SCOPES: [(&str, bool); 6] = [
    ("openid", true),
    ("profile", true),
    ("library:read", true),
    ("playback", true),
    ("library:manage", false),
    ("admin", false),
];

#[component]
pub fn AppsPage() -> impl IntoView {
    let page = live(None, admin::apps, |live| view! { <Apps live /> }.into_any());
    view! { <Admin title="Apps">{page}</Admin> }
}

#[component]
fn Apps(live: Live<Vec<App>>) -> impl IntoView {
    let adding = RwSignal::new(false);
    let actions = view! { <AddButton id="register-app" text="Register app" adding /> };
    let add = move || {
        adding
            .get()
            .then(|| view! { <AddApp adding reload=live.reload /> })
    };
    let list = move || {
        let apps = live.data.get();
        if apps.is_empty() {
            return view! { <Nothing id="no-apps" text="No apps registered." /> }.into_any();
        }
        apps.into_iter()
            .map(|app| view! { <AppCard app reload=live.reload /> })
            .collect_view()
            .into_any()
    };
    view! {
        <Section id="apps" title="Apps" actions=actions.into_any()>
            {add}
            {list}
        </Section>
    }
}

fn tick(name: &'static str, value: &'static str, checked: bool, label: AnyView) -> impl IntoView {
    view! {
        <label class="flex items-center gap-2 text-sm">
            <input
                type="checkbox"
                name=name
                value=value
                checked=checked
                class="size-4 accent-accent"
            />
            {label}
        </label>
    }
}

#[component]
fn AddApp(adding: RwSignal<bool>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let new = NewApp {
            name: form.text("name"),
            redirect_uris: form
                .text("redirects")
                .split_whitespace()
                .map(String::from)
                .collect(),
            scopes: form.all("scopes"),
            grant_types: form.all("grants"),
        };
        actor.run(async move { admin::create_app(&new).await }, move |()| {
            adding.try_set(false);
            actor.flash.info("App registered.");
        });
    };
    let grants = GRANTS
        .map(|(grant, label, on)| tick("grants", grant, on, label.into_any()))
        .collect_view();
    let scopes = SCOPES
        .map(|(scope, on)| {
            tick(
                "scopes",
                scope,
                on,
                view! { <code>{scope}</code> }.into_any(),
            )
        })
        .collect_view();
    view! {
        <Card id="register-app-card">
            <h3 class="mb-4 font-semibold">"Register an app"</h3>
            <form id="register-app-form" on:submit=submit>
                <Field id="client_name" name="name" label="Name" required=true />
                <label class="mb-3 block">
                    <span class=LABEL_CLASS>"Redirect URIs, one per line"</span>
                    <textarea
                        id="client_redirect_uris"
                        name="redirects"
                        rows="3"
                        placeholder="https://app.example.com/callback"
                        class=FIELD_CLASS
                    ></textarea>
                </label>
                <fieldset class="mb-4">
                    <legend class=LABEL_CLASS>"Grants"</legend>
                    {grants}
                </fieldset>
                <fieldset class="mb-4">
                    <legend class=LABEL_CLASS>"Scopes it may be granted"</legend>
                    <div class="grid grid-cols-2 sm:grid-cols-3">{scopes}</div>
                </fieldset>
                <div class="flex gap-2">
                    <button class=primary() disabled=actor.busy>
                        "Register"
                    </button>
                    <button type="button" class=ghost(Size::Md) on:click=move |_| adding.set(false)>
                        "Cancel"
                    </button>
                </div>
            </form>
        </Card>
    }
}

fn grant_label(grant: &str) -> String {
    if grant == DEVICE_GRANT {
        "device code".to_string()
    } else {
        grant.replace('_', " ")
    }
}

fn tags(values: impl IntoIterator<Item = String>) -> impl IntoView {
    values
        .into_iter()
        .map(|text| view! { <Tag text kind=TagKind::Plain /> })
        .collect_view()
}

#[component]
fn AppCard(app: App, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let id = app.client_id.clone();
    let question = format!("Remove {}? Everyone using it is signed out.", app.name);
    let remove = move |_| {
        if confirm(&question) {
            let id = id.clone();
            actor.tell("App removed.", async move { admin::delete_app(&id).await });
        }
    };
    let button = (!app.built_in).then(|| {
        view! {
            <button
                id=format!("remove-app-{}", app.client_id)
                class=danger(Size::Sm)
                on:click=remove
            >
                "Remove"
            </button>
        }
    });
    let built_in = app
        .built_in
        .then(|| view! { <Tag text="built in" kind=TagKind::Accent /> });
    let redirects = (!app.redirect_uris.is_empty()).then(|| {
        let uris = app
            .redirect_uris
            .into_iter()
            .map(|uri| view! { <code class="block text-xs">{uri}</code> })
            .collect_view();
        view! {
            <dt class="text-muted">"Redirects"</dt>
            <dd>{uris}</dd>
        }
    });
    view! {
        <Card id=format!("app-{}", app.client_id)>
            <header class="flex flex-wrap items-start justify-between gap-3">
                <div>
                    <h3 class="flex flex-wrap items-center gap-2 font-semibold">
                        {app.name} {built_in}
                    </h3>
                    <p class="text-sm text-muted">
                        <code>{app.client_id.clone()}</code>
                        {format!(" · added {}", since(&app.created_at))}
                    </p>
                </div>
                {button}
            </header>
            <dl class="mt-4 grid grid-cols-[6rem_1fr] gap-y-2 text-sm">
                <dt class="text-muted">"Scopes"</dt>
                <dd class="flex flex-wrap gap-1">{tags(app.scopes)}</dd>
                <dt class="text-muted">"Grants"</dt>
                <dd class="flex flex-wrap gap-1">
                    {tags(app.grant_types.into_iter().map(|grant| grant_label(&grant)))}
                </dd>
                {redirects}
            </dl>
        </Card>
    }
}
