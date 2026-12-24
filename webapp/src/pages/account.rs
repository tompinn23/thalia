//! The account pages: the profile, email and password, playback languages, signed-in devices, and
//! what this browser can play.

use leptos::ev;
use leptos::prelude::*;
use leptos_meta::Title;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::api::{self, Device, Email, Me, PasswordChange, Preferences, Role, SubtitleMode};
use crate::components::{
    Avatar, Card, FIELD_CLASS, LABEL_CLASS, Nothing, PageHeader, Section, Size, Variant,
    button_class, confirm,
};
use crate::flash::use_flash;
use crate::form::{Field, Submitted};
use crate::format::since;
use crate::pages::loaded;
use crate::shell::{SignOutForm, use_me};

/// The "Account" heading over one section.
#[component]
fn Account(id: &'static str, title: &'static str, children: Children) -> impl IntoView {
    view! {
        <Title text=title />
        <PageHeader title="Account" />
        <Section id title>
            {children()}
        </Section>
    }
}

// ---- profile ----

#[component]
pub fn ProfilePage() -> impl IntoView {
    let me = use_me();
    let flash = use_flash();
    let sign_out = Action::new_local(move |(): &()| async move {
        match api::sign_out_everywhere().await {
            // This session is over too: the server sends the page to sign in.
            Ok(()) => window()
                .location()
                .reload()
                .expect("a page can load itself again"),
            Err(error) => flash.error(&error),
        }
    });
    let sign_out_everywhere = move |_| {
        if confirm("Sign out on every device?") {
            sign_out.dispatch(());
        }
    };
    let who = move || {
        me.get().map(|Me { username, role, .. }| {
            let role = match role {
                Role::Admin => "Administrator",
                Role::User => "User",
            };
            view! {
                <div class="flex items-center gap-4">
                    <Avatar name=username.clone() size="size-12 text-lg" />
                    <div>
                        <h3 class="text-lg font-semibold">{username}</h3>
                        <p class="text-sm text-muted">{role}</p>
                    </div>
                </div>
            }
        })
    };
    view! {
        <Account id="profile" title="Profile">
            <article class="border border-line bg-surface p-5">
                {who} <div class="mt-6 flex flex-wrap gap-2">
                    <SignOutForm id="profile-sign-out-form">
                        <button class=button_class(Variant::Ghost, Size::Md)>"Sign out"</button>
                    </SignOutForm>
                    <button
                        type="button"
                        id="sign-out-everywhere"
                        class=button_class(Variant::Danger, Size::Md)
                        disabled=sign_out.pending()
                        on:click=sign_out_everywhere
                    >
                        "Sign out everywhere"
                    </button>
                </div>
            </article>
        </Account>
    }
}

// ---- email and password ----

#[component]
pub fn EmailAndPasswordPage() -> impl IntoView {
    let saved = LocalResource::new(api::email);
    let path = "/account/email-and-password".to_string();
    let email = loaded(path, saved, "No account", |Email { email }| {
        view! { <EmailForm email=email.unwrap_or_default() /> }.into_any()
    });
    view! {
        <Account id="email-and-password" title="Email & password">
            {email}
            <PasswordForm />
        </Account>
    }
}

#[component]
fn EmailForm(email: String) -> impl IntoView {
    let flash = use_flash();
    let save = Action::new_local(move |email: &Email| {
        let email = email.clone();
        async move {
            match api::save_email(&email).await {
                Ok(()) if email.email.is_none() => flash.info("Email removed."),
                Ok(()) => flash.info("Email saved."),
                Err(error) => flash.error(&error),
            }
        }
    });
    let submit = move |event: ev::SubmitEvent| {
        save.dispatch(Email {
            email: Submitted::of(&event).filled("email"),
        });
    };
    view! {
        <Card id="email-card">
            <form id="email-form" on:submit=submit>
                <Field
                    id="user_email"
                    name="email"
                    label="Notification email (optional)"
                    kind="email"
                    value=email
                    autocomplete="email"
                />
                <button class=button_class(Variant::Primary, Size::Md) disabled=save.pending()>
                    "Save email"
                </button>
            </form>
        </Card>
    }
}

#[component]
fn PasswordForm() -> impl IntoView {
    let flash = use_flash();
    let me = use_me();
    let save = Action::new_local(move |(current, new): &(String, String)| {
        let change = PasswordChange {
            current_password: current.clone(),
            new_password: new.clone(),
        };
        async move {
            match api::change_password(&change).await {
                // This session is over too: the server sends the page to sign in.
                Ok(()) => window()
                    .location()
                    .reload()
                    .expect("a page can load itself again"),
                Err(error) => flash.error(&error),
            }
        }
    });
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let new = form.text("new");
        if new != form.text("confirmation") {
            flash.problem("The new passwords don't match.");
            return;
        }
        save.dispatch((form.text("current"), new));
    };
    view! {
        <Card id="password-card">
            <form id="password-form" on:submit=submit>
                // For password managers.
                <input
                    type="text"
                    name="username"
                    autocomplete="username"
                    value=move || me.get().map(|me| me.username)
                    readonly
                    hidden
                />
                <Field
                    id="current_password"
                    name="current"
                    label="Current password"
                    kind="password"
                    autocomplete="current-password"
                    required=true
                />
                <Field
                    id="new_password"
                    name="new"
                    label="New password"
                    kind="password"
                    autocomplete="new-password"
                    required=true
                />
                <Field
                    id="new_password_confirmation"
                    name="confirmation"
                    label="Confirm new password"
                    kind="password"
                    autocomplete="new-password"
                    required=true
                />
                <button class=button_class(Variant::Primary, Size::Md) disabled=save.pending()>
                    "Change password and sign out"
                </button>
            </form>
        </Card>
    }
}

// ---- playback preferences ----

const CHOICES: usize = 3;

/// As the server suggests them (`preferences::LANGUAGES`): ISO 639-2/B.
const LANGUAGES: [&str; 20] = [
    "eng", "jpn", "fre", "ger", "spa", "ita", "por", "kor", "chi", "rus", "dut", "swe", "nor",
    "dan", "fin", "pol", "tur", "ara", "heb", "hin",
];

const SUBTITLE_MODES: [(&str, SubtitleMode); 4] = [
    ("Never", SubtitleMode::Off),
    ("Only for foreign-language parts", SubtitleMode::Forced),
    (
        "When I'm not hearing one of my languages",
        SubtitleMode::Foreign,
    ),
    ("Always", SubtitleMode::Always),
];

#[component]
pub fn PlaybackPage() -> impl IntoView {
    let saved = LocalResource::new(api::preferences);
    let path = "/account/playback".to_string();
    let form = loaded(path, saved, "No preferences", |preferences| {
        view! { <PlaybackForm preferences /> }.into_any()
    });
    view! {
        <Account id="playback" title="Playback">
            {form}
        </Account>
    }
}

/// The languages in up to three selects, most wanted first. One saved some other way that isn't
/// among the choices is offered too.
#[component]
fn Languages(
    id: &'static str,
    legend: &'static str,
    languages: RwSignal<[String; CHOICES]>,
) -> impl IntoView {
    let selects = (0..CHOICES)
        .map(|index| {
            let saved = languages.with_untracked(|l| l[index].clone());
            let other = (!saved.is_empty() && !LANGUAGES.contains(&saved.as_str()))
                .then(|| view! { <option value=saved.clone()>{saved.clone()}</option> });
            view! {
                <select
                    id=format!("{id}-{index}")
                    aria-label=format!("{legend} {}", index + 1)
                    class=FIELD_CLASS
                    prop:value=move || languages.with(|l| l[index].clone())
                    on:change=move |event| {
                        languages.update(|l| l[index] = event_target_value(&event));
                    }
                >
                    <option value="">{if index == 0 { "No preference" } else { "—" }}</option>
                    {LANGUAGES.map(|code| view! { <option value=code>{code}</option> })}
                    {other}
                </select>
            }
        })
        .collect_view();
    view! {
        <fieldset class="mb-4">
            <legend class=LABEL_CLASS>{legend}</legend>
            <div class="grid gap-2 sm:grid-cols-3">{selects}</div>
        </fieldset>
    }
}

fn slots(languages: &[String]) -> [String; CHOICES] {
    std::array::from_fn(|index| languages.get(index).cloned().unwrap_or_default())
}

fn chosen(slots: [String; CHOICES]) -> Vec<String> {
    slots.into_iter().filter(|l| !l.is_empty()).collect()
}

#[component]
fn PlaybackForm(preferences: Preferences) -> impl IntoView {
    let flash = use_flash();
    let audio = RwSignal::new(slots(&preferences.audio_languages));
    let subtitles = RwSignal::new(slots(&preferences.subtitle_languages));
    let mode = RwSignal::new(preferences.subtitle_mode);
    let save = Action::new_local(move |(): &()| {
        let preferences = Preferences {
            audio_languages: chosen(audio.get_untracked()),
            subtitle_languages: chosen(subtitles.get_untracked()),
            subtitle_mode: mode.get_untracked(),
        };
        async move {
            match api::save_preferences(&preferences).await {
                Ok(saved) => {
                    audio.try_set(slots(&saved.audio_languages));
                    subtitles.try_set(slots(&saved.subtitle_languages));
                    flash.info("Saved.");
                }
                Err(error) => flash.error(&error),
            }
        }
    });
    let modes = SUBTITLE_MODES
        .iter()
        .enumerate()
        .map(|(index, (label, value))| {
            view! {
                <option value=index selected=*value == preferences.subtitle_mode>
                    {*label}
                </option>
            }
        })
        .collect_view();
    view! {
        <form
            id="playback-form"
            class="border border-line bg-surface p-5"
            on:submit=move |event: ev::SubmitEvent| {
                event.prevent_default();
                save.dispatch(());
            }
        >
            <Languages id="audio" legend="Audio language" languages=audio />
            <Languages id="subtitles" legend="Subtitle language" languages=subtitles />
            <label class="mb-4 block">
                <span class=LABEL_CLASS>"Show subtitles"</span>
                <select
                    id="subtitle-mode"
                    class=FIELD_CLASS
                    on:change=move |event| {
                        let select = event
                            .target()
                            .expect("a change event has a target")
                            .unchecked_into::<web_sys::HtmlSelectElement>();
                        mode.set(SUBTITLE_MODES[select.selected_index() as usize].1);
                    }
                >
                    {modes}
                </select>
            </label>
            <button class=button_class(Variant::Primary, Size::Md) disabled=save.pending()>
                "Save"
            </button>
        </form>
    }
}

// ---- devices ----

#[component]
pub fn DevicesPage() -> impl IntoView {
    let devices = LocalResource::new(api::devices);
    let path = "/account/devices".to_string();
    let list = loaded(path, devices, "No devices", move |list| {
        if list.is_empty() {
            return view! { <Nothing id="no-devices" text="Nothing else is signed in." /> }
                .into_any();
        }
        let on_signed_out = Callback::new(move |()| devices.refetch());
        view! {
            <ul id="device-list" class="divide-y divide-line border border-line bg-surface">
                {list
                    .into_iter()
                    .map(|device| view! { <DeviceRow device on_signed_out /> })
                    .collect_view()}
            </ul>
        }
        .into_any()
    });
    view! {
        <Account id="devices" title="Devices">
            {list}
        </Account>
    }
}

#[component]
fn DeviceRow(device: Device, on_signed_out: Callback<()>) -> impl IntoView {
    let flash = use_flash();
    let detail = format!(
        "{} · signed in {} · last used {}",
        device.client_name,
        since(&device.signed_in),
        since(&device.last_used),
    );
    let id = device.id.clone();
    let sign_out = Action::new_local(move |(): &()| {
        let id = id.clone();
        async move {
            match api::sign_out_device(&id).await {
                Ok(()) => on_signed_out.run(()),
                Err(error) => flash.error(&error),
            }
        }
    });
    view! {
        <li id=format!("devices-{}", device.id) class="flex items-center justify-between gap-4 px-5 py-3">
            <div class="min-w-0">
                <p class="truncate font-semibold">
                    {device.device.unwrap_or_else(|| "Unknown device".to_string())}
                </p>
                <p class="text-sm text-muted">{detail}</p>
            </div>
            <button
                type="button"
                class=button_class(Variant::Ghost, Size::Md)
                disabled=sign_out.pending()
                on:click=move |_| {
                    sign_out.dispatch(());
                }
            >
                "Sign out"
            </button>
        </li>
    }
}

// ---- this device ----

// web-sys has no ManagedMediaSource, which is all iPhones have.
#[wasm_bindgen(inline_js = "
const mse = () => window.ManagedMediaSource || window.MediaSource
export const hasMediaSource = () => !!mse()
export const canPlay = (type) =>
  document.createElement('video').canPlayType(type) !== '' || !!mse()?.isTypeSupported?.(type)
")]
extern "C" {
    #[wasm_bindgen(js_name = hasMediaSource)]
    fn has_media_source() -> bool;
    #[wasm_bindgen(js_name = canPlay)]
    fn can_play(media_type: &str) -> bool;
}

type Formats = &'static [(&'static str, &'static str)];

const FORMATS: [(&str, Formats); 3] = [
    (
        "Video",
        &[
            ("H.264", r#"video/mp4; codecs="avc1.640028""#),
            ("HEVC", r#"video/mp4; codecs="hvc1.1.6.L120.90""#),
            ("HEVC Main 10", r#"video/mp4; codecs="hvc1.2.4.L153.B0""#),
            ("AV1", r#"video/mp4; codecs="av01.0.08M.08""#),
            ("VP9", r#"video/webm; codecs="vp9""#),
        ],
    ),
    (
        "Audio",
        &[
            ("AAC", r#"audio/mp4; codecs="mp4a.40.2""#),
            ("AC-3", r#"audio/mp4; codecs="ac-3""#),
            ("E-AC-3", r#"audio/mp4; codecs="ec-3""#),
            ("Opus", r#"audio/webm; codecs="opus""#),
            ("FLAC", r#"audio/mp4; codecs="flac""#),
            ("MP3", "audio/mpeg"),
        ],
    ),
    (
        "Containers and streaming",
        &[
            ("MP4", "video/mp4"),
            ("WebM", "video/webm"),
            ("Matroska", "video/x-matroska"),
            ("HLS (native)", "application/vnd.apple.mpegurl"),
        ],
    ),
];

#[component]
pub fn ThisDevicePage() -> impl IntoView {
    let group = |title: &'static str, rows: Vec<(&'static str, bool)>| {
        view! {
            <div class="border border-line bg-surface">
                <h3 class="border-b border-line px-4 py-2 font-semibold">{title}</h3>
                <ul class="divide-y divide-line text-sm">
                    {rows
                        .into_iter()
                        .map(|(name, yes)| {
                            let (class, answer) = if yes {
                                ("text-emerald-300", "Yes")
                            } else {
                                ("text-muted", "No")
                            };
                            view! {
                                <li class="flex justify-between px-4 py-2">
                                    <span>{name}</span>
                                    <span class=class>{answer}</span>
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            </div>
        }
    };
    let formats = FORMATS
        .iter()
        .map(|(title, formats)| {
            let rows = formats
                .iter()
                .map(|(name, media_type)| (*name, can_play(media_type)))
                .collect();
            group(title, rows)
        })
        .collect_view();
    view! {
        <Account id="this-device" title="This device">
            <div id="device-report" class="grid gap-6 sm:grid-cols-2">
                {formats}
                {group("Browser", vec![("Media Source Extensions", has_media_source())])}
            </div>
        </Account>
    }
}
