//! The server's settings, and the addresses apps may reach it at: automatic until an admin adds
//! or removes one, then the `server.endpoints` setting.

use futures::try_join;
use leptos::ev;
use leptos::prelude::*;

use super::{Actor, Admin, LIST_CLASS, Live, SettingsForm, ghost, live, primary, use_actor};
use crate::api::admin::{self, DetectedAddress, Setting, SettingGroup, SystemInfo};
use crate::components::{Card, Section, Size};
use crate::form::{Field, Submitted};

const ENDPOINTS_KEY: &str = "server.endpoints";

#[component]
pub fn ServerPage() -> impl IntoView {
    let load = || async { try_join!(admin::system_info(), admin::settings()) };
    let page = live(None, load, |live| view! { <Server live /> }.into_any());
    view! {
        <Admin title="Server">
            <Section id="server" title="Server">
                {page}
            </Section>
        </Admin>
    }
}

#[component]
fn Server(live: Live<(SystemInfo, Vec<Setting>)>) -> impl IntoView {
    let info = Memo::new(move |_| live.data.with(|(info, _)| info.clone()));
    let settings = Live {
        data: Signal::derive(move || live.data.with(|(_, settings)| settings.clone())),
        reload: live.reload,
    };
    view! {
        <Card id="server-info">
            <h3 class="font-semibold">{move || info.with(|i| i.name.clone())}</h3>
            <p class="mt-1 text-sm text-muted">{move || info.with(|i| i.version.clone())}</p>
        </Card>
        <Endpoints info settings />
        <SettingsForm
            id="server-settings"
            settings
            groups=&[SettingGroup::Server]
            except=ENDPOINTS_KEY
        />
    }
}

/// "http-10-0-0-2-7896", for an address in an id.
fn dom_key(url: &str) -> String {
    url.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Saves the list of addresses, None for the automatic one, then does `done`.
fn save(actor: Actor, urls: Option<Vec<String>>, done: impl FnOnce() + 'static) {
    let value = urls.map(|urls| urls.join(","));
    let request = async move { admin::save_setting(ENDPOINTS_KEY, value.as_deref()).await };
    actor.run(request, move |()| {
        done();
        actor.flash.info("Saved.");
    });
}

/// Addresses the server found that aren't in the list yet.
fn detected_card(new: Vec<DetectedAddress>, add: impl Fn(String) + Copy + 'static) -> AnyView {
    if new.is_empty() {
        return view! {
            <Card id="detected-addresses">
                <p class="text-sm text-muted">"No other addresses found."</p>
            </Card>
        }
        .into_any();
    }
    let rows = new
        .into_iter()
        .map(
            |DetectedAddress {
                 url,
                 interface_name,
             }| {
                let key = dom_key(&url);
                let new = url.clone();
                view! {
                    <li
                        id=format!("detected-{key}")
                        class="flex items-center justify-between px-3 py-2"
                    >
                        <div>
                            <code class="text-sm">{url}</code>
                            <span class="ml-2 text-xs text-muted">{interface_name}</span>
                        </div>
                        <button
                            id=format!("add-detected-{key}")
                            class=ghost(Size::Sm)
                            on:click=move |_| add(new.clone())
                        >
                            "Add"
                        </button>
                    </li>
                }
            },
        )
        .collect_view();
    view! {
        <Card id="detected-addresses">
            <h3 class="font-semibold">"Addresses found"</h3>
            <ul class=format!("mt-3 {LIST_CLASS}")>{rows}</ul>
        </Card>
    }
    .into_any()
}

#[component]
fn Endpoints(info: Memo<SystemInfo>, settings: Live<Vec<Setting>>) -> impl IntoView {
    let actor = use_actor(settings.reload);
    let urls = Memo::new(move |_| info.with(|i| i.endpoints.clone()));
    let saved = Memo::new(move |_| {
        settings.data.with(|all| {
            all.iter()
                .any(|s| s.key == ENDPOINTS_KEY && s.value.is_some())
        })
    });
    let found = RwSignal::new(None::<Vec<DetectedAddress>>);
    let with = move |url: String| {
        let mut all = urls.get_untracked();
        all.push(url);
        Some(all)
    };

    let rows = move || {
        let all = urls.get();
        let removable = all.len() > 1;
        all.into_iter()
            .map(|url| {
                let key = dom_key(&url);
                let gone = url.clone();
                let remove = move |_| {
                    let mut left = urls.get_untracked();
                    left.retain(|other| *other != gone);
                    save(actor, Some(left), || {});
                };
                view! {
                    <li
                        id=format!("endpoint-{key}")
                        class="flex items-center justify-between px-3 py-2"
                    >
                        <code class="text-sm">{url}</code>
                        {removable
                            .then(|| {
                                view! {
                                    <button
                                        id=format!("remove-endpoint-{key}")
                                        class=ghost(Size::Sm)
                                        on:click=remove
                                    >
                                        "Remove"
                                    </button>
                                }
                            })}
                    </li>
                }
            })
            .collect_view()
    };
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        if let Some(url) = form.filled("url") {
            save(actor, with(url), move || form.reset());
        }
    };
    let form = view! {
            <form id="add-endpoint-form" class="mt-4 flex items-end gap-2" on:submit=submit>
                <div class="grow">
                    <Field
                        id="endpoint_url"
                        name="url"
                        label="Add an address"
                        placeholder="https://media.example.com"
                        required=true
                    />
                </div>
                <button id="add-endpoint" class=format!("mb-3 {}", primary()) disabled=actor.busy>
                    "Add"
                </button>
            </form>
    };
    let add_detected = move |url| save(actor, with(url), || {});
    let detected = move || {
        let mut new = found.get()?;
        urls.with(|urls| new.retain(|address| !urls.contains(&address.url)));
        Some(detected_card(new, add_detected))
    };
    let reset = move || {
        saved.get().then(|| {
            view! {
                <button
                    id="reset-endpoints"
                    class=ghost(Size::Sm)
                    on:click=move |_| save(actor, None, || {})
                >
                    "Back to automatic"
                </button>
            }
        })
    };
    view! {
        <Card id="endpoints">
            <div class="flex flex-wrap items-baseline justify-between gap-3">
                <h3 class="font-semibold">"Addresses apps can use"</h3>
                <div class="flex gap-2">
                    {reset}
                    <button
                        id="detect-addresses"
                        class=ghost(Size::Sm)
                        disabled=actor.busy
                        on:click=move |_| {
                            actor
                                .run(
                                    admin::detect_addresses(),
                                    move |addresses| {
                                        found.try_set(Some(addresses));
                                    },
                                )
                        }
                    >
                        "Detect addresses"
                    </button>
                </div>
            </div>
            <ul class=format!("mt-3 {LIST_CLASS}")>{rows}</ul>
            {form}
        </Card>
        {detected}
    }
}
