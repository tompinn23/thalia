//! Security policy settings, signing keys, and the audit log, which "Load more" pages through.

use chrono::Utc;
use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use super::{SettingsValues, admin, danger, ghost, save_settings, settings_form, table};
use crate::db::models::AuditEvent;
use crate::error::ApiError;
use crate::security::{Key, alarming};
use crate::server::settings::Setting;
use crate::web::params;
use crate::web::ui::components::{Size, TagKind, checkbox, empty, fragments, section, tag};
use crate::web::ui::helpers::ago;
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const GROUPS: [&str; 1] = ["security"];
const AUDIT_PAGE: i64 = 50;

#[derive(Deserialize)]
pub struct Filter {
    #[serde(default)]
    problems: bool,
}

#[derive(Event)]
pub enum SecurityEvent {
    #[event(form)]
    SaveSettings(SettingsValues),
    Rotate {
        immediate: bool,
    },
    #[event(form)]
    Filter(Filter),
    More,
}

pub struct Security {
    settings: Vec<Setting>,
    keys: Vec<Key>,
    problems_only: bool,
    /// The newest events, unfiltered.
    events: Vec<AuditEvent>,
    total: i64,
}

fn key_state(key: &Key) -> &'static str {
    let now = Utc::now();
    match key.retired_at {
        Some(at) if at.0 <= now => "retired",
        Some(_) => "retiring",
        None if key.activates_at.0 > now => "pending",
        None => "signing",
    }
}

fn key_table(keys: &[Key]) -> Rendered {
    if keys.is_empty() {
        return empty("no-keys", "No keys yet.");
    }
    let rows = keys
        .iter()
        .map(|key| {
            let state = key_state(key);
            let kind = if state == "pending" {
                TagKind::Accent
            } else {
                TagKind::Plain
            };
            let short: String = key.kid.chars().take(16).collect();
            html! {
                <tr>
                    <td><code>{short}</code></td>
                    <td>"Access tokens"</td>
                    <td>{tag(kind, state)}</td>
                    <td>{ago(key.created_at.0)}</td>
                    <td>{ago(key.activates_at.0)}</td>
                    <td>{key.retired_at.map(|at| ago(at.0))}</td>
                </tr>
            }
        })
        .collect();
    let table = table(
        "key-table",
        &[
            "Key",
            "Used for",
            "State",
            "Published",
            "Signs from",
            "Retires",
        ],
        rows,
    );
    html! { <div class="overflow-x-auto border border-line bg-surface">{table}</div> }
}

fn audit_row(event: &AuditEvent) -> Rendered {
    let class = if alarming(&event.event_type) {
        "border-t border-line text-danger"
    } else {
        "border-t border-line"
    };
    let account = event
        .username
        .clone()
        .or_else(|| event.user_id.map(|id| format!("#{id}")))
        .unwrap_or_else(|| "–".to_string());
    let actor = event
        .actor_id
        .filter(|actor| Some(*actor) != event.user_id)
        .map(|actor| html! { <span class="text-muted">{format!(" by #{actor}")}</span> });
    html! {
        <tr id={format!("events-{}", event.id)} class={class}>
            <td class="px-3 py-2">{ago(event.inserted_at.0)}</td>
            <td class="px-3 py-2">{event.event_type.replace('_', " ")}</td>
            <td class="px-3 py-2">{account} {actor}</td>
            <td class="px-3 py-2"><code>{event.ip.as_deref().unwrap_or("–")}</code></td>
            <td class="px-3 py-2 text-muted">{event.detail.as_deref()}</td>
        </tr>
    }
}

impl Security {
    /// Appends the next page of the audit log.
    async fn load_audit(&mut self, cx: &Cx<'_>) -> ViewResult<()> {
        let page = params::Page {
            limit: AUDIT_PAGE,
            offset: self.events.len() as i64,
        };
        let page = cx.app.security.list_audit_events(page).await?;
        self.events.extend(page.items);
        self.total = page.total;
        Ok(())
    }

    fn audit(&self) -> Rendered {
        let shown: Vec<&AuditEvent> = self
            .events
            .iter()
            .filter(|e| !self.problems_only || alarming(&e.event_type))
            .collect();
        let none = shown.is_empty().then(|| {
            html! {
                <tr id="audit-empty">
                    <td colspan="5" class="px-3 py-6 text-center text-muted">"Nothing to show."</td>
                </tr>
            }
        });
        let rows = keyed(shown, |e| e.id, audit_row);
        let headers = ["When", "Event", "Account", "IP", "Detail"]
            .iter()
            .map(|header| html! { <th class="px-3 py-2">{*header}</th> })
            .collect();
        let older = self.total - self.events.len() as i64;
        let more = (older > 0).then(|| {
            html! {
                <button id="audit-more" class={ghost(Size::Md)} phx-click={SecurityEvent::More}>
                    {format!("Load more ({older} older)")}
                </button>
            }
        });
        html! {
            <div class="overflow-x-auto border border-line bg-surface">
                <table class="w-full text-left text-sm">
                    <thead class="text-xs uppercase tracking-wide text-muted">
                        <tr>{fragments(headers)}</tr>
                    </thead>
                    <tbody id="audit-events">{none} {rows}</tbody>
                </table>
            </div>
            {more}
        }
    }
}

impl Page for Security {
    type Params = ();
    type Event = SecurityEvent;
    const ACCESS: Access = Access::Admin;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        let mut page = Security {
            settings: cx.app.server_settings.list(&GROUPS).await?,
            keys: cx.app.security.list_keys().await?,
            problems_only: false,
            events: vec![],
            total: 0,
        };
        page.load_audit(cx).await?;
        Ok(Loaded::Show(page))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: SecurityEvent) -> ViewResult<(Self, Go)> {
        match event {
            SecurityEvent::SaveSettings(values) => {
                save_settings(cx, &self.settings, &values).await?;
                self.settings = cx.app.server_settings.list(&GROUPS).await?;
            }
            SecurityEvent::Rotate { immediate } => {
                cx.app
                    .security
                    .rotate_keys(&cx.viewer.scope(), immediate)
                    .await
                    .map_err(ApiError::from)?;
                self.keys = cx.app.security.list_keys().await?;
            }
            SecurityEvent::Filter(filter) => self.problems_only = filter.problems,
            SecurityEvent::More => self.load_audit(cx).await?,
        }
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        "Security".into()
    }

    fn path(&self) -> String {
        "/admin/security".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let policy = settings_form(
            "security-settings",
            &self.settings,
            SecurityEvent::SAVE_SETTINGS,
        );
        let rotate = html! {
            <button
                id="rotate-keys"
                class={ghost(Size::Md)}
                phx-click={SecurityEvent::Rotate { immediate: false }}
                data-confirm="Rotate keys? The new key signs in a few minutes; nobody is signed out."
            >
                "Rotate"
            </button>
            <button
                id="rotate-keys-now"
                class={danger(Size::Md)}
                phx-click={SecurityEvent::Rotate { immediate: true }}
                data-confirm="Sign everyone out, you included?"
            >
                "Rotate now, revoke all"
            </button>
        };
        let filter = html! {
            <form id="audit-filter" phx-change={SecurityEvent::FILTER}>
                {checkbox("filter_problems", "problems", "Problems only", self.problems_only, false)}
            </form>
        };
        admin(html! {
            {section("policy", "Policy", None, policy)}
            {section("keys", "Signing keys", Some(rotate), key_table(&self.keys))}
            {section("audit", "Audit log", Some(filter), self.audit())}
        })
    }
}
