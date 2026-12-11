//! The admin pages, and what they share: the heading, tables, pills, and the settings form of
//! the server, playback and security pages.

use std::collections::BTreeMap;

use lv::{FormEvent, Rendered, ViewResult, html};

use crate::server::settings::{Setting, SettingError, Type};
use crate::web::ui::components::{
    Input, Size, Variant, button_class, checkbox, empty, fragments, page_header,
};
use crate::web::ui::view::Cx;

pub mod apps;
pub mod health;
pub mod libraries;
pub mod logs;
pub mod metadata;
pub mod playback;
pub mod security;
pub mod server;
pub mod tasks;
pub mod users;

/// The "Admin" heading over a page's sections.
fn admin(content: Rendered) -> Rendered {
    html! {
        <div>
            {page_header("Admin", None, None)}
            {content}
        </div>
    }
}

fn primary() -> String {
    button_class(Variant::Primary, Size::Md)
}

fn ghost(size: Size) -> String {
    button_class(Variant::Ghost, size)
}

fn danger(size: Size) -> String {
    button_class(Variant::Danger, size)
}

/// A text-only button that opens or does something on a card.
fn text_button(active: bool) -> &'static str {
    if active {
        "cursor-pointer transition hover:text-accent text-accent"
    } else {
        "cursor-pointer transition hover:text-accent text-muted"
    }
}

/// A table of `rows`, each a `<tr>`.
fn table(id: &str, headers: &[&str], rows: Vec<Rendered>) -> Rendered {
    let headers = headers
        .iter()
        .map(|header| html! { <th>{*header}</th> })
        .collect();
    html! {
        <table class="w-full text-left text-sm [&_th]:px-3 [&_th]:py-2 [&_th]:text-xs [&_th]:uppercase [&_th]:tracking-wide [&_th]:text-muted [&_td]:border-t [&_td]:border-line [&_td]:px-3 [&_td]:py-2">
            <thead><tr>{fragments(headers)}</tr></thead>
            <tbody id={id}>{fragments(rows)}</tbody>
        </table>
    }
}

/// The settings form's fields, by setting key.
pub type SettingsValues = BTreeMap<String, String>;

fn setting_field(setting: &Setting) -> Rendered {
    let id = format!("setting-{}", setting.key);
    let locked = setting.source == "locked";
    let field = if setting.setting_type == Type::Bool {
        let value = setting.value.as_ref().or(setting.default_value.as_ref());
        checkbox(
            &id,
            &setting.key,
            &setting.label,
            value.is_some_and(|v| v == "true"),
            locked,
        )
    } else {
        Input {
            id: &id,
            name: &setting.key,
            kind: if setting.setting_type == Type::Int {
                "number"
            } else {
                "text"
            },
            label: Some(&setting.label),
            value: setting.value.as_deref().unwrap_or_default(),
            placeholder: setting.default_value.as_deref(),
            min: setting.min,
            max: setting.max,
            disabled: locked,
            ..Default::default()
        }
        .render()
    };
    let mut help = setting.help.clone();
    if setting.setting_type == Type::Origins {
        help.push_str(" Comma separated.");
    }
    if setting.restart {
        help.push_str(" Takes effect after a restart.");
    }
    if locked {
        help.push_str(" Set when the server started; can't be changed here.");
    }
    html! {
        <div class="mb-2">
            {field}
            <p class="-mt-2 mb-3 text-xs text-muted">{help}</p>
        </div>
    }
}

/// Edits a list of settings in one form.
fn settings_form(id: &str, settings: &[Setting], submit: FormEvent) -> Rendered {
    if settings.is_empty() {
        return empty(&format!("{id}-empty"), "No settings to show yet.");
    }
    let pending: Vec<&str> = settings
        .iter()
        .filter(|s| s.pending_restart)
        .map(|s| s.label.as_str())
        .collect();
    let pending = (!pending.is_empty()).then(|| {
        let text = format!(
            "Restart calliope for these to take effect: {}.",
            pending.join(", ")
        );
        html! { <p class="mb-4 text-sm text-accent">{text}</p> }
    });
    let fields = settings.iter().map(setting_field).collect();
    html! {
        <form id={id} phx-submit={submit} class="border border-line bg-surface p-5">
            {pending}
            {fragments(fields)}
            <button class={primary()} phx-disable-with="Saving…">"Save"</button>
        </form>
    }
}

/// What the submitted form asks of `setting`: None to leave it, Some(None) to go back to the
/// default, Some(Some) to set it.
fn change<'a>(setting: &Setting, values: &'a SettingsValues) -> Option<Option<&'a str>> {
    if setting.source == "locked" {
        return None;
    }
    let sent = values.get(&setting.key).map(String::as_str);
    if setting.setting_type == Type::Bool {
        // An unticked box sends nothing.
        let new = if sent.is_some() { "true" } else { "false" };
        let old = setting.value.as_ref().or(setting.default_value.as_ref());
        return (old.map(String::as_str) != Some(new)).then_some(Some(new));
    }
    let new = sent?;
    let new = (!new.is_empty()).then_some(new);
    (new != setting.value.as_deref()).then_some(new)
}

/// Saves each changed setting of `shown`, saying how it went.
async fn save_settings(
    cx: &mut Cx<'_>,
    shown: &[Setting],
    values: &SettingsValues,
) -> ViewResult<()> {
    let scope = cx.viewer.scope();
    let mut errors = Vec::new();
    for setting in shown {
        let Some(value) = change(setting, values) else {
            continue;
        };
        match cx
            .app
            .server_settings
            .save_setting(&scope, &setting.key, value)
            .await
        {
            Ok(_) => {}
            Err(error @ SettingError::Db(_)) => return Err(error.into()),
            Err(error) => errors.push(format!("{}: {error}", setting.label)),
        }
    }
    if errors.is_empty() {
        cx.flash.info("Saved.");
    } else {
        cx.flash.error(errors.join(" "));
    }
    Ok(())
}
