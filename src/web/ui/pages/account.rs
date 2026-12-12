//! The account pages: the profile, playback languages, signed-in devices, what this browser can
//! play, and the notification email and password.

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use crate::preferences::{self, PlaybackChanges, PreferencesError};
use crate::users::{Device, UsersError};
use crate::web::ui::components::{
    CardKind, Choice, Input, LABEL_CLASS, Size, Variant, avatar, button_class, card, choice, empty,
    fragments, meta, page_header, section, select,
};
use crate::web::ui::helpers::ago;
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

/// The "Account" heading over one section.
fn account(content: Rendered) -> Rendered {
    html! {
        <div>
            {page_header("Account", None, None)}
            {content}
        </div>
    }
}

fn primary() -> String {
    button_class(Variant::Primary, Size::Md)
}

// ---- profile ----

#[derive(Event)]
pub enum ProfileEvent {
    SignOutEverywhere,
}

pub struct Profile;

impl Page for Profile {
    type Params = ();
    type Event = ProfileEvent;

    async fn load(_cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Profile))
    }

    async fn handle(self, cx: &mut Cx<'_>, event: ProfileEvent) -> ViewResult<(Self, Go)> {
        let ProfileEvent::SignOutEverywhere = event;
        cx.app
            .users
            .sign_out_everywhere(&cx.viewer.scope(), cx.viewer.user.id)
            .await?;
        Ok((self, Go::Redirect("/users/log-in".into())))
    }

    fn title(&self) -> String {
        "Account".into()
    }

    fn path(&self) -> String {
        "/account".into()
    }

    fn render(&self, viewer: &Viewer) -> Rendered {
        let user = &viewer.user;
        let role = if user.is_admin() {
            "Administrator"
        } else {
            "User"
        };
        let content = html! {
            <div class="flex items-center gap-4">
                {avatar(&user.username, "size-12 text-lg")}
                <div>
                    <h3 class="text-lg font-semibold">{user.username.as_str()}</h3>
                    {meta(role)}
                </div>
            </div>
            <dl class="mt-5 grid grid-cols-[8rem_1fr] gap-y-2 text-sm">
                <dt class="text-muted">"Notifications"</dt>
                <dd>
                    {user.email.as_deref().unwrap_or("No email")}
                    " · "
                    <a
                        href="/users/settings"
                        data-phx-link="redirect"
                        data-phx-link-state="push"
                        class="text-accent hover:underline"
                    >
                        "Change"
                    </a>
                </dd>
            </dl>
            <div class="mt-6 flex flex-wrap gap-2">
                <a
                    href="/users/log-out"
                    data-method="delete"
                    data-to="/users/log-out"
                    data-csrf={viewer.csrf.as_str()}
                    class={button_class(Variant::Ghost, Size::Md)}
                >
                    "Sign out"
                </a>
                <button
                    id="sign-out-everywhere"
                    class={button_class(Variant::Danger, Size::Md)}
                    phx-click={ProfileEvent::SignOutEverywhere}
                    data-confirm="Sign out on every device?"
                >
                    "Sign out everywhere"
                </button>
            </div>
        };
        account(section(
            "profile",
            "Profile",
            None,
            card(None, CardKind::Normal, content),
        ))
    }
}

// ---- playback preferences ----

const CHOICES: usize = 3;

#[derive(Deserialize)]
pub struct PlaybackForm {
    #[serde(default)]
    audio_languages: Vec<String>,
    #[serde(default)]
    subtitle_languages: Vec<String>,
    subtitle_mode: String,
}

#[derive(Event)]
pub enum PlaybackEvent {
    #[event(form)]
    Save(PlaybackForm),
}

pub struct Playback {
    prefs: preferences::Playback,
}

/// Blank selects come as "": dropped.
fn chosen(languages: Vec<String>) -> Vec<String> {
    languages.into_iter().filter(|l| !l.is_empty()).collect()
}

fn languages(field: &str, legend: &str, id: &str, saved: &[String]) -> Rendered {
    let choices: Vec<Choice> = preferences::LANGUAGES
        .iter()
        .map(|code| choice(*code, *code))
        .collect();
    let selects = (0..CHOICES)
        .map(|index| {
            select(
                &format!("{id}-{index}"),
                field,
                None,
                &choices,
                saved.get(index).map_or("", String::as_str),
                Some(if index == 0 { "No preference" } else { "—" }),
            )
        })
        .collect();
    html! {
        <fieldset class="mb-4">
            <legend class={LABEL_CLASS}>{legend}</legend>
            <div class="grid gap-2 sm:grid-cols-3">{fragments(selects)}</div>
        </fieldset>
    }
}

impl Page for Playback {
    type Params = ();
    type Event = PlaybackEvent;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        let prefs = cx.app.preferences.get_playback(&cx.viewer.scope()).await?;
        Ok(Loaded::Show(Playback { prefs }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: PlaybackEvent) -> ViewResult<(Self, Go)> {
        let PlaybackEvent::Save(form) = event;
        let changes = PlaybackChanges {
            audio_languages: Some(chosen(form.audio_languages)),
            subtitle_languages: Some(chosen(form.subtitle_languages)),
            subtitle_mode: Some(form.subtitle_mode),
        };
        match cx
            .app
            .preferences
            .save_playback(&cx.viewer.scope(), changes)
            .await
        {
            Ok(prefs) => {
                self.prefs = prefs;
                cx.flash.info("Saved.");
            }
            Err(error @ PreferencesError::Db(_)) => return Err(error.into()),
            Err(error) => cx.flash.error(error),
        }
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        "Playback".into()
    }

    fn path(&self) -> String {
        "/account/playback".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let modes: Vec<Choice> = preferences::SUBTITLE_MODES
            .iter()
            .map(|(label, value)| choice(*label, *value))
            .collect();
        let form = html! {
            <form id="playback-form" phx-submit={PlaybackEvent::SAVE} class="border border-line bg-surface p-5">
                {languages("audio_languages", "Audio language", "audio", &self.prefs.audio_languages)}
                <p class="text-xs text-muted">
                    "The first of these a video has is played. Otherwise it plays its usual track."
                </p>
                {languages("subtitle_languages", "Subtitle language", "subtitles", &self.prefs.subtitle_languages)}
                {select("subtitle-mode", "subtitle_mode", Some("Show subtitles"), &modes, &self.prefs.subtitle_mode, None)}
                <p class="-mt-2 mb-4 text-xs text-muted">
                    "Applies when you haven't picked a track yourself while watching."
                </p>
                <button class={primary()} phx-disable-with="Saving…">"Save"</button>
            </form>
        };
        account(section("playback", "Playback", None, form))
    }
}

// ---- devices ----

#[derive(Event)]
pub enum DevicesEvent {
    SignOut { id: String },
}

pub struct Devices {
    devices: Vec<Device>,
}

impl Page for Devices {
    type Params = ();
    type Event = DevicesEvent;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        let devices = cx.app.users.list_devices(cx.viewer.user.id).await?;
        Ok(Loaded::Show(Devices { devices }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: DevicesEvent) -> ViewResult<(Self, Go)> {
        let DevicesEvent::SignOut { id } = event;
        match cx.app.users.sign_out_device(&cx.viewer.scope(), &id).await {
            Ok(()) => self.devices.retain(|device| device.id != id),
            Err(error @ UsersError::Db(_)) => return Err(error.into()),
            Err(error) => cx.flash.error(error),
        }
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        "Devices".into()
    }

    fn path(&self) -> String {
        "/account/devices".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let none = self
            .devices
            .is_empty()
            .then(|| empty("no-devices", "Nothing else is signed in."));
        let rows = keyed(
            &self.devices,
            |device| device.id.clone(),
            |device| {
                let when = |at: Option<crate::db::Ts>| at.map_or_else(|| "–".into(), |t| ago(t.0));
                let detail = format!(
                    "{} · signed in {} · last used {}",
                    device.client_name,
                    when(device.signed_in_at),
                    when(device.last_used_at)
                );
                html! {
                    <li id={format!("devices-{}", device.id)} class="flex items-center justify-between gap-4 px-5 py-3">
                        <div>
                            <p class="font-semibold">{device.device.as_deref().unwrap_or("Unknown device")}</p>
                            {meta(detail)}
                        </div>
                        <button
                            class={button_class(Variant::Ghost, Size::Md)}
                            phx-click={DevicesEvent::SignOut { id: device.id.clone() }}
                        >
                            "Sign out"
                        </button>
                    </li>
                }
            },
        );
        let list = html! {
            {none}
            <ul id="device-list" class="divide-y divide-line border border-line bg-surface">{rows}</ul>
        };
        account(section("devices", "Devices", None, list))
    }
}

// ---- this device ----

/// What the `DeviceProbe` hook found: groups of (format, can it be played).
type Report = Vec<(String, Vec<(String, bool)>)>;

#[derive(Event)]
pub enum ProbeEvent {
    Probed { report: Report },
}

pub struct ThisDevice {
    report: Option<Report>,
}

impl Page for ThisDevice {
    type Params = ();
    type Event = ProbeEvent;

    async fn load(_cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(ThisDevice { report: None }))
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: ProbeEvent) -> ViewResult<(Self, Go)> {
        let ProbeEvent::Probed { report } = event;
        Ok((
            ThisDevice {
                report: Some(report),
            },
            Go::Stay,
        ))
    }

    fn title(&self) -> String {
        "This device".into()
    }

    fn path(&self) -> String {
        "/device".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let body = match &self.report {
            None => html! { <p class="text-sm text-muted">"Probing this browser…"</p> },
            Some(report) => {
                let groups = report
                    .iter()
                    .map(|(group, rows)| {
                        let rows = rows
                            .iter()
                            .map(|(name, ok)| {
                                let (class, answer) = if *ok {
                                    ("text-emerald-300", "Yes")
                                } else {
                                    ("text-muted", "No")
                                };
                                html! {
                                    <li class="flex justify-between px-4 py-2">
                                        <span>{name}</span>
                                        <span class={class}>{answer}</span>
                                    </li>
                                }
                            })
                            .collect();
                        html! {
                            <div class="border border-line bg-surface">
                                <h2 class="border-b border-line px-4 py-2 font-semibold">{group}</h2>
                                <ul class="divide-y divide-line text-sm">{fragments(rows)}</ul>
                            </div>
                        }
                    })
                    .collect();
                html! {
                    <div id="device-report" class="grid max-w-3xl gap-6 sm:grid-cols-2">
                        {fragments(groups)}
                    </div>
                }
            }
        };
        let about = html! { "What this browser can play, without the server converting it." };
        html! {
            <div>
                {page_header("This device", Some(about), None)}
                <div id="device-probe" phx-hook="DeviceProbe" class="px-[clamp(16px,4vw,48px)]">{body}</div>
            </div>
        }
    }
}

// ---- email and password ----

#[derive(Deserialize)]
pub struct EmailForm {
    email: String,
}

#[derive(Event)]
pub enum SettingsEvent {
    #[event(form)]
    UpdateEmail(EmailForm),
}

pub struct Settings {
    email: String,
    errors: Vec<String>,
}

impl Page for Settings {
    type Params = ();
    type Event = SettingsEvent;
    const ACCESS: Access = Access::Recent;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Settings {
            email: cx.viewer.user.email.clone().unwrap_or_default(),
            errors: vec![],
        }))
    }

    async fn handle(self, cx: &mut Cx<'_>, event: SettingsEvent) -> ViewResult<(Self, Go)> {
        let SettingsEvent::UpdateEmail(form) = event;
        // Sudo mode may have run out since the page was opened.
        if let Err(refusal) = cx.viewer.check(Access::Recent) {
            return Ok((self, Go::Redirect(refusal.path().into())));
        }
        let email = form.email.trim().to_string();
        match cx.app.users.set_email(cx.viewer.user.id, &email).await {
            Ok(()) => {
                cx.flash.info(if email.is_empty() {
                    "Email removed."
                } else {
                    "Email saved."
                });
                // The viewer is read again for the next event; the form keeps what was typed.
                Ok((
                    Settings {
                        email,
                        errors: vec![],
                    },
                    Go::Stay,
                ))
            }
            Err(UsersError::Invalid(fields)) => Ok((
                Settings {
                    email,
                    errors: fields.get("email").to_vec(),
                },
                Go::Stay,
            )),
            Err(error) => Err(error.into()),
        }
    }

    fn title(&self) -> String {
        "Email & password".into()
    }

    fn path(&self) -> String {
        "/users/settings".into()
    }

    fn render(&self, viewer: &Viewer) -> Rendered {
        let email = html! {
            <form id="email_form" phx-submit={SettingsEvent::UPDATE_EMAIL}>
                {Input {
                    id: "user_email",
                    name: "email",
                    kind: "email",
                    label: Some("Notification email (optional)"),
                    value: &self.email,
                    errors: &self.errors,
                    autocomplete: Some("email"),
                    ..Default::default()
                }
                .render()}
                <p class="-mt-2 mb-4 text-xs text-muted">
                    "Used only for notifications, never for logging in. Leave blank to remove it."
                </p>
                <button class={primary()} phx-disable-with="Saving...">"Save Email"</button>
            </form>
        };
        // A plain form: changing the password makes a new session cookie.
        let password = html! {
            <form id="password_form" action="/users/update-password" method="post">
                <input type="hidden" name="_csrf_token" value={viewer.csrf.as_str()}>
                <input type="hidden" name="user[username]" autocomplete="username" value={viewer.user.username.as_str()}>
                {Input {
                    id: "user_password",
                    name: "user[password]",
                    kind: "password",
                    label: Some("New password"),
                    autocomplete: Some("new-password"),
                    required: true,
                    ..Default::default()
                }
                .render()}
                {Input {
                    id: "user_password_confirmation",
                    name: "user[password_confirmation]",
                    kind: "password",
                    label: Some("Confirm new password"),
                    autocomplete: Some("new-password"),
                    ..Default::default()
                }
                .render()}
                <button class={primary()}>"Save Password"</button>
            </form>
        };
        let cards = html! {
            {card(None, CardKind::Normal, email)}
            {card(None, CardKind::Normal, password)}
        };
        account(section(
            "email-and-password",
            "Email & password",
            None,
            cards,
        ))
    }
}
